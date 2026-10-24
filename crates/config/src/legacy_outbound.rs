use clap::Args;

/// Legacy overrides are accepted only by the offline migration command.
#[derive(Args)]
pub struct LegacyOutbound {
    #[arg(long, env = "FIREMAGE_EGRESS_UPSTREAM", hide_env_values = true, value_parser = crate::unechoed::Unechoed(crate::settings::parse_upstream))]
    egress_upstream: Option<firemage_egress_policy::UpstreamProxy>,
    #[arg(long, env = "FIREMAGE_OUTBOUND_PROXY_OWNER")]
    outbound_proxy_owner: Option<String>,
}
impl LegacyOutbound {
    pub fn apply(self, mut server: crate::Server) -> crate::Server {
        server.egress_upstream = self.egress_upstream.or(server.egress_upstream);
        server.outbound_proxy_owner = self.outbound_proxy_owner.or(server.outbound_proxy_owner);
        server
    }
}
pub fn ensure_no_legacy_outbound_environment() -> anyhow::Result<()> {
    anyhow::ensure!(
        std::env::var_os("FIREMAGE_EGRESS_UPSTREAM").is_none()
            && std::env::var_os("FIREMAGE_OUTBOUND_PROXY_OWNER").is_none(),
        "legacy outbound environment overrides require migrate-outbound; remove them before ordinary startup"
    );
    Ok(())
}
