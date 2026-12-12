use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldAccess {
    Editable,
    Locked,
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerField {
    pub name: String,
    pub label: String,
    pub group: &'static str,
    pub access: FieldAccess,
    pub sensitive: bool,
    pub unit: Option<&'static str>,
    pub restart_required: bool,
}

/// Every server field must have a classification before the management API accepts it.
pub fn server_field(name: &str) -> anyhow::Result<ServerField> {
    use FieldAccess::{Editable, Locked};
    let (group, access) = match name {
        "updater" => ("Updater", Editable),
        "updater.public_key" => ("Updater", Locked),
        // A page cannot change what script it loads; only the host's file or environment may.
        "rum" => ("Browser telemetry", Locked),
        "telemetry" => ("Server telemetry", Locked),
        "public_url" | "session_ttl" | "session_max_lifetime" | "api_token_max_ttl" => {
            ("Browser access", Editable)
        }
        "listen" | "unix_socket" | "unix_socket_mode" | "unix_socket_gid" | "tls_cert"
        | "tls_key" => ("Listener", Locked),
        "oidc_issuer" | "oidc_client_id" | "oidc_client_secret" | "oidc_outbound" => {
            ("OIDC", Editable)
        }
        "oidc_ca_cert" => ("OIDC", Locked),
        "asset_max_bytes" | "snapshot_max_bytes" | "oci_cache_max_bytes" => {
            ("Runtime and storage", Editable)
        }
        "firecracker"
        | "firecracker_args"
        | "firemage_guest_bin_path"
        | "database"
        | "database_journal"
        | "data_dir"
        | "kernel_dir"
        | "asset_dir"
        | "snapshot_dir" => ("Runtime and storage", Locked),
        "allow_trusted_vms"
        | "allow_external_vms"
        | "allow_unrestricted_raw_api"
        | "extraction_isolation"
        | "jailer"
        | "jailer_uid_base"
        | "jailer_uid_count"
        | "jailer_cgroup_parent"
        | "external_socket_roots" => ("VM isolation", Locked),
        "service_map_policy" => ("Managed networking", Editable),
        "outbound_configuration_version"
        | "network_route_table"
        | "network_rule_priority"
        | "unix_tunnel_grants"
        | "outbound_dns_delegations"
        | "socks_udp_relay_grants"
        | "outbound_private_hosts"
        | "outbound_proxy_owner"
        | "egress_upstream" => ("Managed networking", Locked),
        "mount_policy" | "credential_workers" | "local_asset_roots" => {
            ("Mounts and credentials", Locked)
        }
        "network_max_rows"
        | "network_pcap_max_bytes"
        | "network_pcap_full"
        | "serial_max_bytes"
        | "serial_max_segments"
        | "log_format"
        | "log_slow_query_ms"
        | "log_slow_outbound_ms" => ("Hardware and monitoring", Editable),
        "hardware" | "log_path" | "webui_dir" => ("Hardware and monitoring", Locked),
        _ => anyhow::bail!("{name} has no configuration field classification"),
    };
    let unit = match name {
        "session_ttl" | "session_max_lifetime" | "api_token_max_ttl" => Some("seconds"),
        "asset_max_bytes"
        | "snapshot_max_bytes"
        | "oci_cache_max_bytes"
        | "network_pcap_max_bytes"
        | "serial_max_bytes" => Some("bytes"),
        "network_max_rows" => Some("rows"),
        "serial_max_segments" => Some("segments"),
        "log_slow_query_ms" | "log_slow_outbound_ms" => Some("milliseconds"),
        _ => None,
    };
    Ok(ServerField {
        name: name.to_owned(),
        label: name.replace('_', " "),
        group,
        access,
        sensitive: name == "oidc_client_secret",
        unit,
        restart_required: name != "session_ttl",
    })
}
