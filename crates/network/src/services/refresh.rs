use super::{bank_counters, elements, is_monitored, network_lock, states, udp_active};

pub async fn refresh_service_connections(id: &str) -> anyhow::Result<()> {
    let id = id.to_owned();
    tokio::spawn(async move {
        let _guard = network_lock().lock().await;
        let mutation = crate::routing::Mutation::acquire().await?;
        refresh_locked(&id, &mutation).await
    })
    .await?
}
pub(super) async fn refresh_locked(
    id: &str,
    mutation: &crate::routing::Mutation,
) -> anyhow::Result<()> {
    let reading = if is_monitored(id) {
        Some(crate::counters::raw_guard_counters(id).await?)
    } else {
        None
    };
    let context = {
        let states = states().lock().expect("service network state");
        let Some(state) = states.get(id) else {
            return Ok(());
        };
        state.context.clone()
    };
    let snapshot = crate::routing::Snapshot::gather(mutation).await?;
    let link = crate::routing::ownership::ensure_link(&snapshot, &context.routing, id, None, true)?;
    let tag = link
        .tag
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing routing ownership"))?;
    crate::routing::ownership::ensure_shared(&snapshot, &context.routing)?;
    let rules = {
        let states = states().lock().expect("service network state");
        let Some(state) = states.get(id) else {
            return Ok(());
        };
        if state.grants.is_empty() {
            return Ok(());
        }
        let (_, table) = crate::identifiers(id)?;
        let mut rules = String::new();
        for pair in state
            .context
            .network
            .identity(&state.context.attachment)?
            .pairs()
        {
            let suffix = if pair.is_ipv6() { "6" } else { "" };
            let udp = udp_active(state, pair.is_ipv6());
            for (set, elements) in [
                (
                    format!("service_in{suffix}"),
                    elements(state, false, pair.is_ipv6()),
                ),
                (
                    format!("service_out{suffix}"),
                    elements(state, true, pair.is_ipv6()),
                ),
                (format!("service_udp_active{suffix}"), udp),
            ] {
                rules += &format!("flush set netdev {table} {set}\n");
                if !elements.is_empty() {
                    rules += &format!("add element netdev {table} {set} {{ {elements} }}\n");
                }
            }
        }
        let guards = crate::udp_guard::rules(
            &state.context,
            &state.grants.values().copied().collect::<Vec<_>>(),
            &state.broker_ports,
        )? + &crate::icmp_guard::rules(
            &state.context,
            &state.grants.values().copied().collect::<Vec<_>>(),
            &state.broker_ports,
        )?;
        rules + &super::replacement_guard_rules(id, &guards)?
    };
    mutation
        .nft(&crate::routing::ownership::tagged_rules(&rules, tag)?)
        .await?;
    if let Some(reading) = reading {
        bank_counters(id, reading);
    }
    Ok(())
}
