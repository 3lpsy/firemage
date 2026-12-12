use crate::Server;

/// The server config with every default filled in, as the config view shows it.
pub(crate) fn normalized(config: &Server) -> anyhow::Result<serde_json::Value> {
    let mut config = config.clone();
    config.updater = Some(config.updater());
    let directory = config.data_dir();
    config.data_dir = Some(if directory.is_absolute() {
        directory
    } else {
        std::env::current_dir()?.join(directory)
    });
    config.database = Some(config.database());
    config.kernel_dir = Some(config.kernel_dir());
    config.asset_dir = Some(config.asset_dir());
    config.asset_max_bytes = Some(config.asset_max_bytes());
    config.snapshot_dir = Some(config.snapshot_dir());
    config.snapshot_max_bytes = Some(config.snapshot_max_bytes());
    config.network_route_table = Some(config.network_route_table());
    config.network_rule_priority = Some(config.network_rule_priority());
    config.network_max_rows = Some(config.network_max_rows());
    config.network_pcap_max_bytes = Some(config.network_pcap_max_bytes());
    config.network_pcap_full = Some(config.network_pcap_full());
    config.serial_max_bytes = Some(config.serial_max_bytes());
    config.serial_max_segments = Some(config.serial_max_segments());
    config.log_slow_query_ms = Some(config.log_slow_query_ms());
    config.log_slow_outbound_ms = Some(config.log_slow_outbound_ms());
    config.oci_cache_max_bytes = Some(config.oci_cache_max_bytes());
    config.extraction_isolation = Some(config.extraction_isolation());
    config.session_ttl = Some(config.session_ttl()? as u64);
    config.api_token_max_ttl = Some(config.api_token_max_ttl()? as u64);
    config.session_max_lifetime = Some(config.session_max_lifetime()? as u64);
    if config.unix_socket.is_none() && config.listen.is_none() {
        config.listen = Some(crate::DEFAULT_LISTEN.into());
    }
    config
        .firecracker
        .get_or_insert_with(|| "firecracker".into());
    config.firecracker_args.get_or_insert_with(Vec::new);
    Ok(serde_json::to_value(config)?)
}

pub(crate) fn server_fields(
    value: &serde_json::Value,
) -> anyhow::Result<&serde_json::Map<String, serde_json::Value>> {
    value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("server configuration must serialize to an object"))
}
