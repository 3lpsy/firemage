use super::{
    Phase, RoutingContext, Snapshot, Tag,
    fingerprints::{self, Route},
};
use anyhow::{Context, ensure};

pub(crate) fn table_names(id: &str) -> anyhow::Result<Vec<(&'static str, String)>> {
    let (_, table) = crate::identifiers(id)?;
    Ok(vec![
        ("netdev", table.clone()),
        ("netdev", format!("{table}pending")),
        ("inet", format!("{table}services")),
        ("inet", format!("{table}icmp")),
    ])
}

// Missing objects are valid during cleanup, but repair and reopening require baseline filters.
pub(crate) fn ensure_policy_tables(snapshot: &Snapshot, id: &str) -> anyhow::Result<()> {
    let (_, base) = crate::identifiers(id)?;
    for (family, name) in table_names(id)? {
        if name != format!("{base}pending") {
            ensure!(
                snapshot.table(family, &name).is_some(),
                "missing firewall table {family} {name}; keep traffic gated and repair or Stop the VM"
            );
        }
    }
    Ok(())
}

pub(crate) fn ensure_tables(snapshot: &Snapshot, tag: &Tag) -> anyhow::Result<()> {
    ensure_table_owner(snapshot, &tag.table_owner())
}
pub(crate) fn ensure_table_owner(
    snapshot: &Snapshot,
    tag: &super::tag::TableOwner,
) -> anyhow::Result<()> {
    for (family, name) in table_names(&tag.id.to_string())? {
        if let Some(table) = snapshot.table(family, &name) {
            ensure!(
                table["comment"].as_str() == Some(tag.comment().as_str()),
                "foreign nft table {family} {name}; ownership does not match VM {}",
                tag.id
            );
        }
    }
    Ok(())
}

pub(crate) fn tagged_rules(script: &str, tag: &Tag) -> anyhow::Result<String> {
    let mut script = script.to_owned();
    for (family, name) in table_names(&tag.id.to_string())? {
        let declaration = format!("table {family} {name} {{");
        script = script.replace(
            &declaration,
            &format!("{declaration}\ncomment \"{}\";", tag.table_comment()),
        );
        script = script.replace(
            &format!("add table {family} {name}\n"),
            &format!(
                "add table {family} {name} {{ comment \"{}\"; }}\n",
                tag.table_comment()
            ),
        );
    }
    Ok(script)
}

pub(crate) fn ensure_link<'a>(
    snapshot: &'a Snapshot,
    context: &RoutingContext,
    id: &str,
    expected_index: Option<u32>,
    configured_tuple: bool,
) -> anyhow::Result<&'a super::inspection::Link> {
    let (name, _) = crate::identifiers(id)?;
    let link = snapshot
        .link(&name)
        .with_context(|| format!("managed TAP {name} is missing"))?;
    let tag = link.tag.as_ref().with_context(|| {
        format!("TAP {name} has no Firemage ownership; verified legacy adoption is required")
    })?;
    ensure!(
        tag.is_owner(context, id),
        "foreign TAP {name}; full VM/data-directory ownership differs"
    );
    ensure!(
        expected_index.is_none_or(|index| index == link.index),
        "TAP {name} index changed during mutation"
    );
    ensure!(
        link.raw["linkinfo"]["info_kind"] == "tun"
            && link.raw["linkinfo"]["info_data"]["type"] == "tap",
        "owned interface {name} is not a TAP"
    );
    ensure!(
        !configured_tuple || tag.context == *context,
        "live TAP {name} uses table {} priority {}; configured table {} priority {} requires stopping managed VMs before restart",
        tag.context.table,
        tag.context.priority,
        context.table,
        context.priority
    );
    ensure_tables(snapshot, tag)?;
    Ok(link)
}

pub(crate) fn expected_route(tag: &Tag, tap: &str, ipv6: bool, unreachable: bool) -> Option<Route> {
    tag.identity.for_ipv6(ipv6).map(|pair| Route {
        ipv6,
        table: tag.context.table,
        destination: pair.guest(),
        unreachable,
        device: (!unreachable).then(|| tap.to_owned()),
        source: (!unreachable).then_some(pair.gateway()),
    })
}

pub(crate) fn is_expected_route(route: &Route, tag: &Tag, tap: &str) -> bool {
    let phases = match tag.phase {
        Phase::Fenced => &[true][..],
        Phase::Active | Phase::Creating | Phase::Adopting => &[false][..],
        Phase::Fencing | Phase::Removing => &[false, true][..],
    };
    phases.iter().any(|unreachable| {
        expected_route(tag, tap, route.ipv6, *unreachable).as_ref() == Some(route)
    })
}

pub(crate) fn ensure_shared(snapshot: &Snapshot, context: &RoutingContext) -> anyhow::Result<bool> {
    let marker = snapshot.table("inet", &context.marker_name());
    if let Some(marker) = marker {
        ensure!(
            marker["comment"].as_str() == Some(context.marker_comment().as_str()),
            "routing table {} ownership marker conflicts with priority {}",
            context.table,
            context.priority
        );
        ensure!(
            !snapshot
                .nft_objects
                .iter()
                .any(
                    |object| object.as_object().is_some_and(|object| object.iter().any(
                        |(kind, value)| kind != "table"
                            && value["family"] == "inet"
                            && value["table"] == context.marker_name()
                    ))
                ),
            "routing ownership marker {} contains unexpected objects",
            context.marker_name()
        );
    }
    for link in &snapshot.links {
        if let Some(tag) = &link.tag {
            ensure!(
                tag.context.table != context.table || tag.context.priority == context.priority,
                "routing table {} already uses priority {} on {}",
                context.table,
                tag.context.priority,
                link.name
            );
        }
    }
    for family in 0..2 {
        let at_priority = snapshot.rules[family]
            .iter()
            .filter(|rule| fingerprints::numeric(&rule["priority"]) == Some(context.priority))
            .collect::<Vec<_>>();
        let references = snapshot.rules[family]
            .iter()
            .filter(|rule| fingerprints::numeric(&rule["table"]) == Some(context.table))
            .collect::<Vec<_>>();
        ensure!(
            at_priority.len() <= 1
                && references.len() <= 1
                && at_priority
                    .iter()
                    .chain(&references)
                    .all(|rule| marker.is_some()
                        && fingerprints::is_owned_rule(rule, context.table, context.priority)),
            "foreign or duplicate IPv{} policy rule at priority {} or referencing table {}: {:?}; leave it intact and configure a distinct network_rule_priority/network_route_table",
            if family == 0 { 4 } else { 6 },
            context.priority,
            context.table,
            at_priority.iter().chain(&references).collect::<Vec<_>>()
        );
        for raw in &snapshot.routes[family] {
            if fingerprints::table(raw)? != context.table {
                continue;
            }
            let route = Route::owned(raw, family == 1)
                .with_context(|| format!("foreign route in routing table {}", context.table))?;
            ensure!(
                marker.is_some()
                    && snapshot.links.iter().any(|link| link
                        .tag
                        .as_ref()
                        .is_some_and(|tag| is_expected_route(&route, tag, &link.name))),
                "unexpected route {} in routing table {}",
                route.destination,
                context.table
            );
        }
    }
    Ok(marker.is_some())
}

pub(crate) fn ensure_new(snapshot: &Snapshot, tag: &Tag) -> anyhow::Result<()> {
    let (tap, _) = crate::identifiers(&tag.id.to_string())?;
    ensure!(
        snapshot.link(&tap).is_none(),
        "TAP {tap} already exists; recover or stop its proved owner first"
    );
    ensure_tables(snapshot, tag)?;
    for pair in tag.identity.pairs() {
        ensure!(
            !snapshot
                .links
                .iter()
                .any(|link| link.tag.as_ref().is_some_and(|other| other
                    .identity
                    .pairs()
                    .iter()
                    .any(|other| other.guest() == pair.guest()))),
            "guest address {} is already owned by another managed TAP",
            pair.guest()
        );
        ensure!(
            !snapshot
                .addresses
                .iter()
                .any(|row| row["addr_info"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row["local"]
                        .as_str()
                        .and_then(|s| s.parse::<std::net::IpAddr>().ok())
                        == Some(pair.guest())))),
            "guest address {} is assigned on the host",
            pair.guest()
        );
        ensure!(
            !snapshot.routes[usize::from(pair.is_ipv6())]
                .iter()
                .any(|route| fingerprints::exact_destination(route) == Some(pair.guest())),
            "guest address {} has an unrelated exact host route",
            pair.guest()
        );
    }
    ensure_shared(snapshot, &tag.context)?;
    Ok(())
}
