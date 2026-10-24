use crate::{ClientIdentityConnector, ClientIdentityRequest, resolve, transport};

pub async fn check_client_identity(
    vm: &str,
    rule: &firemage_egress_policy::HttpRule,
    secrets: &dyn firemage_request_signing::SecretResolver,
    connector: &dyn ClientIdentityConnector,
) -> anyhow::Result<()> {
    let credential = rule
        .client_identity
        .clone()
        .ok_or_else(|| anyhow::anyhow!("HTTPS rule has no client credential"))?;
    let host = rule.upstream_host(&firemage_network_types::canonical_host(&rule.host));
    let port = rule.port.unwrap_or(443);
    let upstream = rule
        .upstream
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("unresolved HTTPS upstream"))?
        .resolved_proxy()?;
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        let target = resolve::target(
            &host,
            port,
            &rule.allowed_ips,
            resolve::Scope::Public,
            upstream,
        )
        .await?;
        let stream = transport::connect(&target, upstream, secrets).await?;
        let plain = connector
            .connect(
                ClientIdentityRequest {
                    vm: vm.into(),
                    credential,
                    host,
                    port,
                    cancel: tokio_util::sync::CancellationToken::new(),
                },
                stream,
            )
            .await?;
        drop(plain);
        anyhow::Ok(())
    })
    .await
    .map_err(|_| anyhow::anyhow!("HTTPS credential check exceeded 20 seconds"))?
}
