pub(crate) use super::route_checks::{ensure_no_foreign_references, verify};
use super::{
    Mutation, Snapshot, Tag,
    fingerprints::{self, Route},
    ownership,
};
use anyhow::{Context, ensure};

async fn route_command(mutation: &Mutation, route: &Route, operation: &str) -> anyhow::Result<()> {
    let args = route.arguments(operation);
    mutation
        .ip(&args.iter().map(String::as_str).collect::<Vec<_>>())
        .await
}

pub(crate) async fn ensure_routes(
    mutation: &Mutation,
    tag: &Tag,
    tap: &str,
    unreachable: bool,
) -> anyhow::Result<()> {
    let snapshot = Snapshot::gather(mutation).await?;
    ownership::ensure_link(&snapshot, &tag.context, &tag.id.to_string(), None, true)?;
    let has_marker = ownership::ensure_shared(&snapshot, &tag.context)?;
    if !has_marker {
        mutation
            .nft(&format!(
                "add table inet {} {{ comment \"{}\"; }}\n",
                tag.context.marker_name(),
                tag.context.marker_comment()
            ))
            .await?;
    }
    for pair in tag.identity.pairs() {
        let family = if pair.is_ipv6() { "-6" } else { "-4" };
        let fresh = Snapshot::gather(mutation).await?;
        ownership::ensure_link(
            &fresh,
            &tag.context,
            &tag.id.to_string(),
            snapshot.link(tap).map(|link| link.index),
            true,
        )?;
        ownership::ensure_shared(&fresh, &tag.context)?;
        if !fresh.rules[usize::from(pair.is_ipv6())]
            .iter()
            .any(|rule| fingerprints::is_owned_rule(rule, tag.context.table, tag.context.priority))
        {
            mutation
                .ip(&[
                    family,
                    "rule",
                    "add",
                    "priority",
                    &tag.context.priority.to_string(),
                    "lookup",
                    &tag.context.table.to_string(),
                    "protocol",
                    &super::context::PROTOCOL.to_string(),
                ])
                .await?;
        }
        let expected = ownership::expected_route(tag, tap, pair.is_ipv6(), unreachable)
            .context("missing route identity")?;
        let existing = fresh.routes[usize::from(pair.is_ipv6())]
            .iter()
            .filter(|row| {
                fingerprints::table(row).ok() == Some(tag.context.table)
                    && fingerprints::exact_destination(row) == Some(pair.guest())
            })
            .collect::<Vec<_>>();
        ensure!(
            existing.len() <= 1,
            "duplicate guest routes in table {}",
            tag.context.table
        );
        if let Some(raw) = existing.first() {
            let route = Route::owned(raw, pair.is_ipv6())?;
            ensure!(
                ownership::is_expected_route(&route, tag, tap),
                "guest route changed before replacement"
            );
            if route != expected {
                route_command(mutation, &expected, "replace").await?;
            }
        } else {
            route_command(mutation, &expected, "add").await?;
        }
    }
    Ok(())
}

pub(crate) async fn remove_routes(
    mutation: &Mutation,
    tag: &Tag,
    tap: &str,
    index: u32,
) -> anyhow::Result<()> {
    for pair in tag.identity.pairs() {
        let fresh = Snapshot::gather(mutation).await?;
        ownership::ensure_link(
            &fresh,
            &tag.context,
            &tag.id.to_string(),
            Some(index),
            false,
        )?;
        for raw in &fresh.routes[usize::from(pair.is_ipv6())] {
            if fingerprints::table(raw)? != tag.context.table
                || fingerprints::exact_destination(raw) != Some(pair.guest())
            {
                continue;
            }
            let route = Route::owned(raw, pair.is_ipv6())?;
            ensure!(
                ownership::is_expected_route(&route, tag, tap),
                "owned guest route changed before removal"
            );
            route_command(mutation, &route, "del").await?;
        }
    }
    Ok(())
}

pub(crate) async fn release_shared(
    mutation: &Mutation,
    context: &super::RoutingContext,
) -> anyhow::Result<()> {
    let snapshot = Snapshot::gather(mutation).await?;
    let marker = ownership::ensure_shared(&snapshot, context)?;
    if !marker {
        return Ok(());
    }
    for (index, family) in ["-4", "-6"].into_iter().enumerate() {
        if snapshot.links.iter().any(|link| {
            link.tag.as_ref().is_some_and(|other| {
                other.context.table == context.table
                    && other.identity.for_ipv6(index == 1).is_some()
            })
        }) {
            continue;
        }
        ensure!(
            !snapshot.routes[index]
                .iter()
                .any(|row| fingerprints::table(row).ok() == Some(context.table)),
            "routing table still has routes after its last TAP"
        );
        let fresh = Snapshot::gather(mutation).await?;
        ownership::ensure_shared(&fresh, context)?;
        if fresh.rules[index]
            .iter()
            .any(|rule| fingerprints::is_owned_rule(rule, context.table, context.priority))
        {
            mutation
                .ip(&[
                    family,
                    "rule",
                    "del",
                    "priority",
                    &context.priority.to_string(),
                    "lookup",
                    &context.table.to_string(),
                    "protocol",
                    &super::context::PROTOCOL.to_string(),
                ])
                .await?;
        }
    }
    let fresh = Snapshot::gather(mutation).await?;
    ownership::ensure_shared(&fresh, context)?;
    if !fresh.links.iter().any(|link| {
        link.tag
            .as_ref()
            .is_some_and(|other| other.context.table == context.table)
    }) {
        ensure!(
            fresh
                .rules
                .iter()
                .flatten()
                .all(|rule| fingerprints::numeric(&rule["table"]) != Some(context.table)),
            "routing table still has policy-rule references"
        );
        mutation
            .nft(&format!("delete table inet {}\n", context.marker_name()))
            .await?;
    }
    Ok(())
}
