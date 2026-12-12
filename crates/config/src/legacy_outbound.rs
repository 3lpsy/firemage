pub fn ensure_no_legacy_outbound_environment() -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        std::env::var_os("FIREMAGE_EGRESS_UPSTREAM").is_none()
            && std::env::var_os("FIREMAGE_OUTBOUND_PROXY_OWNER").is_none(),
        "legacy outbound environment overrides require migrate-outbound; remove them before ordinary startup"
    );
    Ok(())
}
