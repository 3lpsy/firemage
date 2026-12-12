use firemage_config::{
    ClientOidc, CredentialWorkerPolicy, HardwareHost, MountHostPolicy, OidcOutbound,
    OutboundDnsDelegation, Rum, ServiceMapHostPolicy, SocksUdpRelayGrant, Telemetry,
    UnixTunnelGrants, Updater,
};

pub(super) fn oidc(value: &str) -> Result<OidcOutbound, String> {
    let config: OidcOutbound = toml::from_str(value)
        .map_err(|_| "oidc-outbound requires owner and connection TOML fields".to_owned())?;
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}

pub(super) fn service_map_policy(value: &str) -> Result<ServiceMapHostPolicy, String> {
    let policy: ServiceMapHostPolicy = toml::from_str(value)
        .map_err(|_| "service-map-policy requires TOML policy fields".to_owned())?;
    policy.ensure_valid().map_err(|error| error.to_string())?;
    Ok(policy)
}

pub(super) fn unix_tunnels(value: &str) -> Result<UnixTunnelGrants, String> {
    let grants: UnixTunnelGrants = serde_json::from_str(value)
        .map_err(|_| "unix-tunnel-grants requires a JSON array of host grants".to_owned())?;
    firemage_unix_tunnel::validate_grants(&grants).map_err(|e| e.to_string())?;
    Ok(grants)
}

pub(super) fn credentials(value: &str) -> Result<CredentialWorkerPolicy, String> {
    let policy: CredentialWorkerPolicy = toml::from_str(value)
        .map_err(|_| "credential-workers requires TOML policy fields".to_owned())?;
    policy.validate().map_err(|error| error.to_string())?;
    Ok(policy)
}

pub(super) fn socks(value: &str) -> Result<SocksUdpRelayGrant, String> {
    let grant: SocksUdpRelayGrant = toml::from_str(value).map_err(|_| {
        "SOCKS UDP relay grant requires owner or owner_username, proxy or proxy_alias, and relays TOML fields".to_owned()
    })?;
    grant.validate().map_err(|error| error.to_string())?;
    Ok(grant)
}

pub(super) fn updater(value: &str) -> Result<Updater, String> {
    let config: Updater =
        toml::from_str(value).map_err(|_| "updater requires TOML fields".to_owned())?;
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}

pub(super) fn mount_policy(value: &str) -> Result<MountHostPolicy, String> {
    let policy: MountHostPolicy =
        toml::from_str(value).map_err(|_| "mount-policy requires TOML policy fields".to_owned())?;
    policy.validate().map_err(|e| e.to_string())?;
    Ok(policy)
}

pub(super) fn telemetry(value: &str) -> Result<Telemetry, String> {
    let config: Telemetry = toml::from_str(value).map_err(|_| "telemetry requires TOML fields")?;
    config.tracing.validate()?;
    Ok(config)
}

pub(super) fn upstream(value: &str) -> Result<firemage_egress_policy::UpstreamProxy, String> {
    let proxy: firemage_egress_policy::UpstreamProxy = toml::from_str(value)
        .map_err(|_| "egress-upstream requires TOML proxy fields".to_owned())?;
    proxy.validate().map_err(|e| e.to_string())?;
    Ok(proxy)
}

pub(super) fn dns_delegation(value: &str) -> Result<OutboundDnsDelegation, String> {
    let delegation: OutboundDnsDelegation = toml::from_str(value).map_err(|_| {
        "DNS delegation requires owner or owner_username, proxy or proxy_alias, and hosts TOML fields"
            .to_owned()
    })?;
    firemage_config::ensure_dns_delegation(&delegation).map_err(|error| error.to_string())?;
    Ok(delegation)
}

pub(super) fn client_oidc(value: &str) -> Result<ClientOidc, String> {
    let config: ClientOidc = toml::from_str(value).map_err(|_| {
        "client-oidc requires TOML proxy and ca_cert fields; use an empty table for Direct"
            .to_owned()
    })?;
    if let Some(proxy) = &config.proxy {
        proxy.validate().map_err(|error| error.to_string())?;
    }
    Ok(config)
}

pub(super) fn client_upstream(value: &str) -> Result<firemage_wire::UpstreamProxy, String> {
    let proxy: firemage_wire::UpstreamProxy = toml::from_str(value)
        .map_err(|_| "client upstream requires TOML proxy fields".to_owned())?;
    proxy.validate().map_err(|error| error.to_string())?;
    Ok(proxy)
}

pub(super) fn hardware(value: &str) -> Result<HardwareHost, String> {
    let config: HardwareHost = serde_json::from_str(value)
        .map_err(|_| "hardware requires a JSON host configuration".to_owned())?;
    config.ensure_valid().map_err(|error| error.to_string())?;
    Ok(config)
}

pub(super) fn rum(value: &str) -> Result<Rum, String> {
    let config: Rum = toml::from_str(value).map_err(|_| "rum requires TOML fields".to_owned())?;
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}
