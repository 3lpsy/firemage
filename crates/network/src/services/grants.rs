use super::*;

pub async fn grant_service_connection(
    id: &str,
    connection: &str,
    grant: ServiceConnectionGrant,
) -> anyhow::Result<()> {
    let (id, connection) = (id.to_owned(), connection.to_owned());
    // Reserve ordering before detaching so cancellation cleanup cannot overtake admission.
    let guard = network_lock().lock().await;
    tokio::spawn(async move {
        let _guard = guard;
        let mutation = crate::routing::Mutation::acquire().await?;
        grant_locked(&id, &connection, grant, &mutation).await
    })
    .await?
}
async fn grant_locked(
    id: &str,
    connection: &str,
    grant: ServiceConnectionGrant,
    mutation: &crate::routing::Mutation,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(connection)?;
    anyhow::ensure!(
        grant.gateway_port > 0 && grant.guest_port > 0,
        "invalid service connection ports"
    );
    anyhow::ensure!(
        (grant.transport == ServiceTransport::Udp) == (grant.socket_mark != 0),
        "UDP service grants require a socket identity mark"
    );
    let (context, populated) = {
        let mut states = states().lock().expect("service network state");
        let state = states
            .get_mut(id)
            .ok_or_else(|| anyhow::anyhow!("service network is not active"))?;
        anyhow::ensure!(
            state.grants.len() < 4096 && !state.grants.contains_key(connection),
            "service connection limit or duplicate lease"
        );
        anyhow::ensure!(
            state
                .context
                .network
                .identity(&state.context.attachment)?
                .for_ipv6(grant.family.is_ipv6())
                .is_some(),
            "service family is not enabled on this VM"
        );
        let populated = !state.grants.is_empty();
        state.grants.insert(connection.into(), grant);
        (state.context.clone(), populated)
    };
    let result = async {
        let snapshot = crate::routing::Snapshot::gather(mutation).await?;
        let link =
            crate::routing::ownership::ensure_link(&snapshot, &context.routing, id, None, true)?;
        let tag = link
            .tag
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("service TAP ownership is missing"))?;
        crate::routing::routes::verify(
            mutation,
            tag,
            &link.name,
            &context.network.policy.host_addresses(),
            &[grant.socket_mark],
        )
        .await?;
        if populated {
            refresh_locked(id, mutation).await
        } else {
            crate::live::replace_rules_locked(std::slice::from_ref(&context), mutation).await
        }
    }
    .await;
    if let Err(error) = result {
        if let Some(state) = states().lock().expect("service network state").get_mut(id) {
            state.grants.remove(connection);
        }
        return Err(error);
    }
    Ok(())
}

pub async fn revoke_service_connection(id: &str, connection: &str) -> anyhow::Result<()> {
    let (id, connection) = (id.to_owned(), connection.to_owned());
    tokio::spawn(async move {
        revoke_locked(&id, &connection, false, crate::routing::Mutation::acquire()).await
    })
    .await?
}
pub async fn revoke_socks_udp_connection(id: &str, connection: &str) -> anyhow::Result<()> {
    let (id, connection) = (id.to_owned(), connection.to_owned());
    tokio::spawn(async move {
        revoke_locked(&id, &connection, true, crate::routing::Mutation::acquire()).await
    })
    .await?
}
async fn revoke_locked(
    id: &str,
    connection: &str,
    full: bool,
    acquire: impl std::future::Future<Output = anyhow::Result<crate::routing::Mutation>>,
) -> anyhow::Result<()> {
    let _guard = network_lock().lock().await;
    let (context, populated) = {
        let mut states = states().lock().expect("service network state");
        let Some(state) = states.get_mut(id) else {
            return Ok(());
        };
        // Retirement survives lock failure; later refreshes must never renew this tuple.
        state.grants.remove(connection);
        (state.context.clone(), !state.grants.is_empty())
    };
    // A retry still removes stale kernel authority even though memory already retired it.
    let mutation = acquire.await?;
    let mutation = &mutation;
    let result = if populated && !full {
        refresh_locked(id, mutation).await
    } else {
        crate::live::replace_rules_locked(std::slice::from_ref(&context), mutation).await
    };
    if let Err(error) = result {
        // Failed revocation must not leave the guest using a stale tuple.
        let _ = crate::routing::suspend_locked(mutation, &context.routing, id).await;
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/revocation_tests.rs"]
mod tests;
