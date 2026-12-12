use super::{Mutation, Phase, RoutingContext, Snapshot, Tag, ownership, routes};
use anyhow::{Context, ensure};

pub(crate) async fn set_phase(
    mutation: &Mutation,
    tag: &Tag,
    index: u32,
    phase: Phase,
) -> anyhow::Result<Tag> {
    let fresh = Snapshot::gather(mutation).await?;
    ownership::ensure_link(
        &fresh,
        &tag.context,
        &tag.id.to_string(),
        Some(index),
        false,
    )?;
    let mut next = tag.clone();
    next.phase = phase;
    let (tap, _) = crate::identifiers(&tag.id.to_string())?;
    mutation
        .ip(&["link", "set", "dev", &tap, "alias", &next.encode()?])
        .await?;
    Ok(next)
}

pub(crate) async fn gate_locked(
    mutation: &Mutation,
    context: &RoutingContext,
    id: &str,
) -> anyhow::Result<(Tag, u32)> {
    let snapshot = Snapshot::gather(mutation).await?;
    let link = ownership::ensure_link(&snapshot, context, id, None, false)?;
    let tag = link.tag.clone().context("missing routing tag")?;
    let (_, table) = crate::identifiers(id)?;
    if !super::traffic_gate::ensure_existing(mutation, &snapshot, &tag, &link.name, &table).await? {
        mutation
            .nft(&super::traffic_gate::render(&tag, &link.name, &table))
            .await?;
    }
    Ok((tag, link.index))
}

pub(crate) async fn suspend_locked(
    mutation: &Mutation,
    context: &RoutingContext,
    id: &str,
) -> anyhow::Result<()> {
    let (tag, index) = gate_locked(mutation, context, id).await?;
    // Quarantine must not turn interrupted removal into an admissible repair state.
    let is_removing = tag.phase == Phase::Removing;
    let tag = if is_removing {
        tag
    } else {
        set_phase(mutation, &tag, index, Phase::Fencing).await?
    };
    let (tap, _) = crate::identifiers(id)?;
    ensure_down_locked(mutation, &tag, index).await?;
    routes::ensure_routes(mutation, &tag, &tap, true).await?;
    if !is_removing {
        set_phase(mutation, &tag, index, Phase::Fenced).await?;
    }
    Ok(())
}

// DOWN retires ordinary routes, so prove every reference before that kernel side effect.
pub(crate) async fn ensure_down_locked(
    mutation: &Mutation,
    tag: &Tag,
    index: u32,
) -> anyhow::Result<()> {
    let fresh = Snapshot::gather(mutation).await?;
    let link = ownership::ensure_link(
        &fresh,
        &tag.context,
        &tag.id.to_string(),
        Some(index),
        false,
    )?;
    ensure!(
        link.tag.as_ref() == Some(tag),
        "TAP ownership changed before DOWN"
    );
    routes::ensure_no_foreign_references(&fresh, tag, &link.name)?;
    mutation
        .ip(&["link", "set", "dev", &link.name, "down"])
        .await
}

pub(crate) async fn open_locked(mutation: &Mutation, tag: &Tag, index: u32) -> anyhow::Result<()> {
    let fresh = Snapshot::gather(mutation).await?;
    ownership::ensure_link(&fresh, &tag.context, &tag.id.to_string(), Some(index), true)?;
    ownership::ensure_shared(&fresh, &tag.context)?;
    ownership::ensure_policy_tables(&fresh, &tag.id.to_string())?;
    let active = set_phase(mutation, tag, index, Phase::Active).await?;
    let (_, table) = crate::identifiers(&active.id.to_string())?;
    let (tap, _) = crate::identifiers(&active.id.to_string())?;
    if super::traffic_gate::ensure_existing(mutation, &fresh, &active, &tap, &table).await? {
        mutation
            .nft(&format!("delete table netdev {table}pending\n"))
            .await?;
    }
    Ok(())
}

// Cleanup uses the retained kernel tuple, so changing host configuration cannot strand its rule.
pub(crate) async fn remove_locked(
    mutation: &mut Mutation,
    context: &RoutingContext,
    id: &str,
) -> anyhow::Result<()> {
    let snapshot = Snapshot::gather(mutation).await?;
    let (tap, _) = crate::identifiers(id)?;
    let tag = if snapshot.link(&tap).is_some() {
        let (tag, index) = gate_locked(mutation, context, id).await?;
        let tag = set_phase(mutation, &tag, index, Phase::Removing).await?;
        ensure_down_locked(mutation, &tag, index).await?;
        routes::remove_routes(mutation, &tag, &tap, index).await?;
        let fresh = Snapshot::gather(mutation).await?;
        ownership::ensure_link(&fresh, context, id, Some(index), false)?;
        routes::ensure_no_foreign_references(&fresh, &tag, &tap)?;
        mutation.ip(&["link", "delete", "dev", &tap]).await?;
        tag.table_owner()
    } else {
        // Individually tagged firewall tables can survive interrupted TAP deletion.
        let mut retained = None;
        for (family, name) in ownership::table_names(id)? {
            if let Some(table) = snapshot.table(family, &name) {
                let comment = table["comment"]
                    .as_str()
                    .context("untagged leftover VM firewall table")?;
                let candidate = super::tag::TableOwner::parse(comment)?;
                ensure!(
                    candidate.is_owner(context, id),
                    "foreign leftover firewall table {name}"
                );
                ensure!(retained.as_ref().is_none_or(|tag: &super::tag::TableOwner| tag.context == candidate.context), "leftover firewall tables disagree about routing ownership");
                retained = Some(candidate);
            }
        }
        if let Some(retained) = retained {
            retained
        } else {
            // No VM object remains. Only the configured shared marker may need final cleanup.
            routes::release_shared(mutation, context).await?;
            return Ok(());
        }
    };
    let fresh = Snapshot::gather(mutation).await?;
    ownership::ensure_table_owner(&fresh, &tag)?;
    let mut script = String::new();
    for (family, name) in ownership::table_names(id)? {
        if fresh.table(family, &name).is_some() {
            script += &format!("delete table {family} {name}\n");
        }
    }
    if !script.is_empty() {
        mutation.nft(&script).await?;
    }
    routes::release_shared(mutation, &tag.context).await?;
    crate::services::forget(id)?;
    Ok(())
}
