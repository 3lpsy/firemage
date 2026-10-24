use sea_orm::ConnectionTrait;

pub(super) async fn policy(
    db: &impl ConnectionTrait,
    owner: &str,
    policy: &firemage_wire::EgressPolicy,
) -> anyhow::Result<()> {
    policy.validate()?;
    policy.ensure_no_inline_upstreams()?;
    for id in policy.proxy_references() {
        crate::upstream_proxy(db, owner, id).await?;
    }
    for name in policy.secret_names() {
        crate::secret(db, owner, name).await?;
    }
    for id in policy.provider_references() {
        let row = crate::credential_provider(db, owner, id).await?;
        let source: firemage_wire::ProviderSource = serde_json::from_str(&row.spec)?;
        anyhow::ensure!(
            source.is_aws_provider(),
            "migration signing provider must supply AWS credentials"
        );
    }
    Ok(())
}
pub(super) async fn connection(
    db: &impl ConnectionTrait,
    owner: &str,
    connection: &firemage_wire::OutboundConnection,
) -> anyhow::Result<()> {
    connection.validate()?;
    if let firemage_wire::OutboundRoute::Proxy { proxy } = &connection.route {
        crate::upstream_proxy(db, owner, proxy).await?;
    }
    Ok(())
}
