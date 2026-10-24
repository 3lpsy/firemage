use crate::{
    RoutingContext, RulesReplacement,
    routing::{Mutation, Snapshot, Tag, ownership, routes},
};
use firemage_wire::{NetworkAttachment, NetworkSpec};

pub fn identifiers(id: &str) -> anyhow::Result<(String, String)> {
    let id = uuid::Uuid::parse_str(id)?;
    let short = id.simple().to_string()[..10].to_owned();
    Ok((format!("fm{short}"), format!("fm{short}")))
}
// Snapshot guests retain the gateway's ARP entry when the TAP is recreated.
pub fn tap_mac(id: &str) -> anyhow::Result<String> {
    let (tap, _) = identifiers(id)?;
    Ok(format!(
        "02:{}:{}:{}:{}:{}",
        &tap[2..4],
        &tap[4..6],
        &tap[6..8],
        &tap[8..10],
        &tap[10..12]
    ))
}

pub async fn create(
    context: &RoutingContext,
    id: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
) -> anyhow::Result<String> {
    create_with_ports(context, id, spec, attachment, &[]).await
}
pub async fn create_with_ports(
    context: &RoutingContext,
    id: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
    ports: &[u16],
) -> anyhow::Result<String> {
    create_with_owner(context, id, spec, attachment, ports, None).await
}
pub async fn create_with_owner(
    context: &RoutingContext,
    id: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
    ports: &[u16],
    uid: Option<u32>,
) -> anyhow::Result<String> {
    create_monitored(context, id, spec, attachment, ports, uid, None).await
}
pub async fn create_monitored(
    context: &RoutingContext,
    id: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
    ports: &[u16],
    uid: Option<u32>,
    monitor: Option<crate::MonitorRules>,
) -> anyhow::Result<String> {
    create_monitored_with_mac(
        context,
        id,
        spec,
        attachment,
        ports,
        uid,
        monitor,
        &tap_mac(id)?,
    )
    .await
}

/// Creates a gated, tagged TAP and verifies exact host routing before opening traffic.
#[allow(clippy::too_many_arguments)]
pub async fn create_monitored_with_mac(
    context: &RoutingContext,
    id: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
    ports: &[u16],
    uid: Option<u32>,
    monitor: Option<crate::MonitorRules>,
    gateway_mac: &str,
) -> anyhow::Result<String> {
    firemage_network_types::ensure_mac(gateway_mac)?;
    let update = RulesReplacement {
        routing: context.clone(),
        id: id.into(),
        network: spec.clone(),
        attachment: attachment.clone(),
        ports: ports.to_vec(),
        monitor,
    };
    let mac = gateway_mac.to_owned();
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mut mutation = Mutation::acquire().await?;
        create_locked(&mut mutation, update, uid, &mac).await
    })
    .await?
}

async fn create_locked(
    mutation: &mut Mutation,
    update: RulesReplacement,
    uid: Option<u32>,
    gateway_mac: &str,
) -> anyhow::Result<String> {
    let (tap, table) = identifiers(&update.id)?;
    let tag = Tag::new(
        &update.id,
        &update.routing,
        update.network.identity(&update.attachment)?,
    )?;
    let mut rules = crate::rules_monitored(
        &tap,
        &table,
        &update.network,
        &update.attachment,
        &update.ports,
        update.monitor,
    )?;
    rules += &crate::udp_guard::rules(&update, &[], &[])?;
    rules += &crate::icmp_guard::rules(&update, &[], &[])?;
    rules = ownership::tagged_rules(&rules, &tag)?;
    crate::topology::ensure_host_targets(&update.network).await?;
    crate::ensure_host_identity(&tag.identity, None)?;
    ownership::ensure_new(&Snapshot::gather(mutation).await?, &tag)?;
    let owner = uid.map(|value| value.to_string());
    let mut args = vec!["tuntap", "add", "dev", &tap, "mode", "tap"];
    if let Some(owner) = &owner {
        args.extend(["user", owner]);
    }
    // Failed creation cannot prove ownership of a same-name interface, including a timed-out add.
    mutation.ip(&args).await.map_err(|error| anyhow::anyhow!("{error:#}; TAP {tap} creation is incomplete/ambiguous; any untagged interface is retained"))?;
    // Pin the created interface before publishing ownership; no address or route exists yet.
    let created = Snapshot::gather(mutation).await?;
    let index = crate::routing::created::empty_tap(&created, &tap, None, uid)?;
    let result = async {
        mutation
            .ip(&["link", "set", "dev", &tap, "alias", &tag.encode()?])
            .await?;
        crate::routing::gate_locked(mutation, &update.routing, &update.id).await?;
        let fresh = Snapshot::gather(mutation).await?;
        ownership::ensure_link(&fresh, &update.routing, &update.id, Some(index), true)?;
        // Remove only this VM's proved stale tables before constructing fresh filters.
        let mut deletes = String::new();
        for (family, name) in ownership::table_names(&update.id)? {
            if name != format!("{table}pending") && fresh.table(family, &name).is_some() {
                deletes += &format!("delete table {family} {name}\n");
            }
        }
        mutation.nft(&(deletes + &rules)).await?;
        mutation
            .ip(&["link", "set", "dev", &tap, "address", gateway_mac])
            .await?;
        crate::topology::configure(mutation, &tag, index, &update.network, &update.attachment)
            .await?;
        routes::verify(
            mutation,
            &tag,
            &tap,
            &update.network.policy.host_addresses(),
            &[],
        )
        .await?;
        crate::routing::open_locked(mutation, &tag, index).await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(error) = result {
        mutation.begin_rollback();
        let inspected = Snapshot::gather(mutation).await?;
        let rollback = if inspected.link(&tap).is_some_and(|link| link.tag.is_none()) {
            crate::routing::created::empty_tap(&inspected, &tap, Some(index), uid)?;
            mutation.ip(&["link", "delete", "dev", &tap]).await
        } else {
            crate::routing::remove_locked(mutation, &update.routing, &update.id).await
        };
        if let Err(rollback) = rollback {
            anyhow::bail!("{error:#}; incomplete owned network cleanup: {rollback:#}");
        }
        return Err(error);
    }
    crate::services::remember(&update);
    Ok(tap)
}

pub async fn remove(context: &RoutingContext, id: &str) -> anyhow::Result<()> {
    let (context, id) = (context.clone(), id.to_owned());
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mut mutation = Mutation::acquire().await?;
        crate::routing::remove_locked(&mut mutation, &context, &id).await
    })
    .await?
}

/// Retains an exact unreachable guest route while the proved owned TAP is disabled.
pub async fn suspend(context: &RoutingContext, id: &str) -> anyhow::Result<()> {
    let (context, id) = (context.clone(), id.to_owned());
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mut mutation = Mutation::acquire().await?;
        let result = crate::routing::suspend_locked(&mutation, &context, &id).await;
        if result.is_err() {
            mutation.begin_rollback();
        }
        result
    })
    .await?
}

#[cfg(test)]
#[path = "tests/creation_tests.rs"]
mod tests;
