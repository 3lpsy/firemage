use crate::CredentialRuntime;
use firemage_egress_proxy::{BrokerGroup, BrokerRoute};
use firemage_wire::NetworkIdentity;
use tokio::sync::OwnedMutexGuard;
use tokio_util::sync::CancellationToken;

impl CredentialRuntime {
    pub(super) async fn publish_credential_broker(
        &self,
        vm: &str,
        identity: NetworkIdentity,
        routes: Vec<BrokerRoute>,
        cancel: &CancellationToken,
    ) -> anyhow::Result<Option<()>> {
        let lock = format!("broker-ports:{vm}");
        let guard = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(None),
            guard = self.lock(&lock) => guard,
        };
        let manager = self.host.platform().egress().await?.clone();
        let group = BrokerGroup::Credentials;
        let retire = routes.is_empty();
        let ports = if retire {
            manager.fence_broker_group(vm, Some(group)).await?;
            manager.broker_ports_except(vm, group).await
        } else {
            manager
                .replace_broker_group(vm, identity, group, routes)
                .await?
        };
        let vm = vm.to_owned();
        complete_publication(guard, cancel, async move {
            if let Err(error) = firemage_network::replace_broker_ports(&vm, ports).await {
                manager.fence_broker_group(&vm, Some(group)).await?;
                tracing::warn!(vm, %error, "credential broker network publication failed");
                return Err(error);
            }
            if retire {
                manager.remove_broker_group(&vm, group).await?;
            }
            tracing::debug!(
                vm,
                log_source = "credentials",
                retire,
                "credential broker published"
            );
            Ok(())
        })
        .await
    }
}

// Stop can drain authority immediately; listener retirement still waits for the admitted mutation.
async fn complete_publication(
    guard: OwnedMutexGuard<()>,
    cancel: &CancellationToken,
    work: impl Future<Output = anyhow::Result<()>> + Send + 'static,
) -> anyhow::Result<Option<()>> {
    let completion = tokio::spawn(async move {
        let _guard = guard;
        work.await
    });
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Ok(None),
        result = completion => result?.map(Some),
    }
}

#[cfg(test)]
mod tests;
