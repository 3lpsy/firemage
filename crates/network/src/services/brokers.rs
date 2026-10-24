use super::{network_lock, states};

/// Exact guest-to-gateway host broker leases, independent of the baseline network policy.
pub async fn replace_broker_ports(id: &str, ports: Vec<u16>) -> anyhow::Result<()> {
    anyhow::ensure!(
        ports.len() <= 32
            && ports.iter().all(|port| *port >= 1024)
            && ports
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == ports.len(),
        "invalid internal broker ports"
    );
    let id = id.to_owned();
    tokio::spawn(async move {
        let _guard = network_lock().lock().await;
        let mutation = crate::routing::Mutation::acquire().await?;
        replace_broker_ports_locked(&id, ports, &mutation).await
    })
    .await?
}

pub(crate) async fn replace_broker_ports_locked(
    id: &str,
    ports: Vec<u16>,
    mutation: &crate::routing::Mutation,
) -> anyhow::Result<()> {
    let (context, previous) = {
        let mut states = states().lock().expect("service network state");
        let state = states
            .get_mut(id)
            .ok_or_else(|| anyhow::anyhow!("broker network is not active"))?;
        anyhow::ensure!(
            ports.iter().all(|port| !state.context.ports.contains(port)),
            "broker port conflicts with egress listener"
        );
        (
            state.context.clone(),
            std::mem::replace(&mut state.broker_ports, ports),
        )
    };
    if let Err(error) =
        crate::live::replace_rules_locked(std::slice::from_ref(&context), mutation).await
    {
        if let Some(state) = states().lock().expect("service network state").get_mut(id) {
            state.broker_ports = previous;
        }
        let _ = crate::routing::suspend_locked(mutation, &context.routing, id).await;
        return Err(error);
    }
    Ok(())
}
