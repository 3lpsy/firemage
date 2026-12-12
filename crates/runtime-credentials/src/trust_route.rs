use firemage_wire::TrustConfiguration;

pub fn ensure_explicit_trust_route(configuration: &TrustConfiguration) -> anyhow::Result<()> {
    if let TrustConfiguration::Ssh {
        connection,
        upstream_proxy_id,
        ..
    } = configuration
    {
        firemage_errors::ensure_valid!(
            connection.is_some() && upstream_proxy_id.is_none(),
            "SSH trust connection must explicitly select Direct or an owned proxy; upstream_proxy_id requires migration"
        );
    }
    Ok(())
}
