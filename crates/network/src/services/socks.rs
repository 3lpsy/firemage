use super::*;

/// A zero guest port admits only initial datagrams from this VM to one marked relay socket.
pub async fn set_socks_udp_connection(
    id: &str,
    connection: &str,
    grant: ServiceConnectionGrant,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(id)?;
    firemage_wire::ensure_asset_id(connection)?;
    anyhow::ensure!(
        grant.gateway_port >= 1024
            && grant.transport == ServiceTransport::Udp
            && grant.socket_mark != 0,
        "invalid SOCKS UDP grant"
    );
    let (id, connection) = (id.to_owned(), connection.to_owned());
    let guard = network_lock().lock().await;
    tokio::spawn(async move {
        let _guard = guard;
        let mutation = crate::routing::Mutation::acquire().await?;
        let context = {
            let mut states = states().lock().expect("service network state");
            let state = states
                .get_mut(&id)
                .ok_or_else(|| anyhow::anyhow!("SOCKS network is not active"))?;
            anyhow::ensure!(
                state.grants.contains_key(&connection) || state.grants.len() < 4096,
                "SOCKS network grant limit reached"
            );
            anyhow::ensure!(
                matches!(
                    state.context.network.policy,
                    firemage_wire::NetworkPolicy::FiremageOnly
                ),
                "SOCKS requires a Firemage-only network"
            );
            anyhow::ensure!(
                state
                    .context
                    .network
                    .identity(&state.context.attachment)?
                    .for_ipv6(grant.family.is_ipv6())
                    .is_some(),
                "SOCKS guest family unavailable"
            );
            if let Some(previous) = state.grants.get(&connection) {
                anyhow::ensure!(
                    previous.gateway_port == grant.gateway_port
                        && previous.family == grant.family
                        && (previous.guest_port == 0 || previous.guest_port == grant.guest_port),
                    "SOCKS grant cannot change its tuple"
                );
            }
            state.grants.insert(connection.clone(), grant);
            state.context.clone()
        };
        let result = async {
            let snapshot = crate::routing::Snapshot::gather(&mutation).await?;
            let link = crate::routing::ownership::ensure_link(
                &snapshot,
                &context.routing,
                &id,
                None,
                true,
            )?;
            let tag = link
                .tag
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("SOCKS TAP ownership is missing"))?;
            crate::routing::routes::verify(
                &mutation,
                tag,
                &link.name,
                &context.network.policy.host_addresses(),
                &[grant.socket_mark],
            )
            .await?;
            crate::live::replace_rules_locked(std::slice::from_ref(&context), &mutation).await
        }
        .await;
        if result.is_err() {
            if let Some(state) = states().lock().expect("service network state").get_mut(&id) {
                state.grants.remove(&connection);
            }
            let _ = crate::routing::suspend_locked(&mutation, &context.routing, &id).await;
        }
        result
    })
    .await?
}
