use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// Runtime-only server tracing as TOML; exporter credentials stay in a private header file.
    pub telemetry: Option<crate::Telemetry>,
    pub updater: Option<crate::Updater>,
    /// Browser RUM for the web UI, as a TOML table; off unless enabled. Changes require a daemon restart.
    pub rum: Option<crate::Rum>,
    /// Written by the coordinated outbound migration; not a runtime override.
    pub outbound_configuration_version: Option<u32>,
    pub credential_workers: Option<crate::CredentialWorkerPolicy>,
    /// Optional host hardware services. Changes require a daemon restart.
    pub hardware: Option<crate::HardwareHost>,
    /// Exact owner-scoped host socket grants. Changes require a daemon restart.
    pub unix_tunnel_grants: Option<crate::UnixTunnelGrants>,
    pub service_map_policy: Option<crate::ServiceMapHostPolicy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbound_proxy_owner: Option<String>,
    pub mount_policy: Option<crate::MountHostPolicy>,
    /// Host-managed override for the guest helper injected during preparation.
    pub firemage_guest_bin_path: Option<PathBuf>,
    pub snapshot_dir: Option<PathBuf>,
    pub snapshot_max_bytes: Option<u64>,
    pub asset_dir: Option<PathBuf>,
    /// Maximum uploaded file size in bytes. Requires a server restart.
    pub asset_max_bytes: Option<u64>,
    pub kernel_dir: Option<PathBuf>,
    pub local_asset_roots: Option<Vec<PathBuf>>,
    pub external_socket_roots: Option<Vec<PathBuf>>,
    pub jailer: Option<PathBuf>,
    pub jailer_uid_base: Option<u32>,
    pub jailer_uid_count: Option<u32>,
    pub jailer_cgroup_parent: Option<String>,
    pub allow_trusted_vms: Option<bool>,
    pub allow_external_vms: Option<bool>,
    pub allow_unrestricted_raw_api: Option<bool>,
    /// Sandbox around debugfs for guest disk reads: full (default), namespaces or none.
    pub extraction_isolation: Option<firemage_wire::ExtractionIsolation>,
    /// Decoded only to plan an offline migration; ordinary startup rejects this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub egress_upstream: Option<firemage_egress_policy::UpstreamProxy>,
    /// Hosts or `*` globs that server-side disk, registry, kernel and asset downloads may
    /// reach on private addresses.
    pub outbound_private_hosts: Option<Vec<String>>,
    /// Host-authorized owner/proxy/hostname grants for remotely resolving resource destinations.
    pub outbound_dns_delegations: Option<Vec<crate::OutboundDnsDelegation>>,
    /// Host-authorized separate UDP relay networks for an owner's SOCKS5 proxy.
    pub socks_udp_relay_grants: Option<Vec<crate::SocksUdpRelayGrant>>,
    /// Numeric routing table for exact managed guest routes. Requires stopped VMs and restart.
    pub network_route_table: Option<u32>,
    /// Early policy rule priority for the managed routing table. Requires restart.
    pub network_rule_priority: Option<u32>,
    /// Network monitoring rows kept per run or Persistent VM before only totals continue.
    pub network_max_rows: Option<u64>,
    /// Total pcap bytes kept per run or Persistent VM (two-file ring).
    pub network_pcap_max_bytes: Option<u64>,
    /// Keep full frame payload in pcap files instead of the first 128 bytes.
    pub network_pcap_full: Option<bool>,
    /// Guest serial output per file before it rotates into a numbered segment.
    pub serial_max_bytes: Option<u64>,
    /// Rotated serial segments kept per run or Persistent VM; rotation deletes the oldest.
    pub serial_max_segments: Option<u64>,
    /// Shared OCI layer cache size kept between pulls; 0 keeps nothing. Requires a restart.
    pub oci_cache_max_bytes: Option<u64>,
    pub public_url: Option<String>,
    pub oidc_client_secret: Option<crate::Secret<String>>,
    pub oidc_ca_cert: Option<PathBuf>,
    pub oidc_outbound: Option<crate::OidcOutbound>,
    pub webui_dir: Option<PathBuf>,
    pub firecracker_args: Option<Vec<String>>,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub listen: Option<String>,
    /// Serve HTTP on this Unix socket instead of TCP. Its parent must already exist.
    pub unix_socket: Option<PathBuf>,
    /// Octal socket permissions: 0600 (default) or 0660 with an explicit group.
    pub unix_socket_mode: Option<String>,
    /// Numeric group that may connect when socket mode is 0660.
    pub unix_socket_gid: Option<u32>,
    pub database: Option<String>,
    /// `delete` (default) or `wal`; WAL adds read-only connections. Requires a restart.
    pub database_journal: Option<firemage_wire::DatabaseJournal>,
    pub data_dir: Option<PathBuf>,
    pub firecracker: Option<PathBuf>,
    /// A CLI session's lifetime, and how long a browser session lasts without activity.
    pub session_ttl: Option<u64>,
    /// Longest a browser session lasts however active it stays. Requires a restart.
    pub session_max_lifetime: Option<u64>,
    pub api_token_max_ttl: Option<u64>,
    pub oidc_issuer: Option<String>,
    pub oidc_client_id: Option<String>,
    /// Also write logs to this file (0600, appended, reopened after rotation). Host-managed.
    pub log_path: Option<PathBuf>,
    /// `text` (default) or `json`; the file only, stderr stays text.
    pub log_format: Option<LogFormat>,
    /// A database statement at least this slow logs a warning; 0 turns it off.
    pub log_slow_query_ms: Option<u64>,
    /// An outbound call at least this slow logs `slow outbound call`; 0 turns it off.
    pub log_slow_outbound_ms: Option<u64>,
    /// `FIREMAGE_TRACING_*`: single keys laid over `telemetry.tracing`. Never read from a file.
    #[serde(skip)]
    pub tracing_overrides: crate::TracingOverrides,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}
impl Server {
    pub fn merge(self, file: Self) -> Self {
        Self {
            telemetry: self.telemetry.or(file.telemetry),
            updater: self.updater.or(file.updater),
            rum: self.rum.or(file.rum),
            outbound_configuration_version: self
                .outbound_configuration_version
                .or(file.outbound_configuration_version),
            hardware: self.hardware.or(file.hardware),
            unix_tunnel_grants: self.unix_tunnel_grants.or(file.unix_tunnel_grants),
            mount_policy: self.mount_policy.or(file.mount_policy),
            credential_workers: self.credential_workers.or(file.credential_workers),
            service_map_policy: self.service_map_policy.or(file.service_map_policy),
            outbound_proxy_owner: self.outbound_proxy_owner.or(file.outbound_proxy_owner),
            firemage_guest_bin_path: self
                .firemage_guest_bin_path
                .or(file.firemage_guest_bin_path),
            snapshot_dir: self.snapshot_dir.or(file.snapshot_dir),
            snapshot_max_bytes: self.snapshot_max_bytes.or(file.snapshot_max_bytes),
            kernel_dir: self.kernel_dir.or(file.kernel_dir),
            asset_dir: self.asset_dir.or(file.asset_dir),
            asset_max_bytes: self.asset_max_bytes.or(file.asset_max_bytes),
            local_asset_roots: self.local_asset_roots.or(file.local_asset_roots),
            external_socket_roots: self.external_socket_roots.or(file.external_socket_roots),
            jailer: self.jailer.or(file.jailer),
            jailer_uid_base: self.jailer_uid_base.or(file.jailer_uid_base),
            jailer_uid_count: self.jailer_uid_count.or(file.jailer_uid_count),
            jailer_cgroup_parent: self.jailer_cgroup_parent.or(file.jailer_cgroup_parent),
            allow_trusted_vms: self.allow_trusted_vms.or(file.allow_trusted_vms),
            allow_external_vms: self.allow_external_vms.or(file.allow_external_vms),
            allow_unrestricted_raw_api: self
                .allow_unrestricted_raw_api
                .or(file.allow_unrestricted_raw_api),
            extraction_isolation: self.extraction_isolation.or(file.extraction_isolation),
            egress_upstream: self.egress_upstream.or(file.egress_upstream),
            outbound_private_hosts: self.outbound_private_hosts.or(file.outbound_private_hosts),
            socks_udp_relay_grants: self.socks_udp_relay_grants.or(file.socks_udp_relay_grants),
            outbound_dns_delegations: self
                .outbound_dns_delegations
                .or(file.outbound_dns_delegations),
            network_route_table: self.network_route_table.or(file.network_route_table),
            network_rule_priority: self.network_rule_priority.or(file.network_rule_priority),
            network_max_rows: self.network_max_rows.or(file.network_max_rows),
            network_pcap_max_bytes: self.network_pcap_max_bytes.or(file.network_pcap_max_bytes),
            network_pcap_full: self.network_pcap_full.or(file.network_pcap_full),
            serial_max_bytes: self.serial_max_bytes.or(file.serial_max_bytes),
            serial_max_segments: self.serial_max_segments.or(file.serial_max_segments),
            oci_cache_max_bytes: self.oci_cache_max_bytes.or(file.oci_cache_max_bytes),
            public_url: self.public_url.or(file.public_url),
            oidc_client_secret: self.oidc_client_secret.or(file.oidc_client_secret),
            oidc_ca_cert: self.oidc_ca_cert.or(file.oidc_ca_cert),
            oidc_outbound: self.oidc_outbound.or(file.oidc_outbound),
            webui_dir: self.webui_dir.or(file.webui_dir),
            firecracker_args: self.firecracker_args.or(file.firecracker_args),
            tls_cert: self.tls_cert.or(file.tls_cert),
            tls_key: self.tls_key.or(file.tls_key),
            listen: self.listen.or(file.listen),
            unix_socket: self.unix_socket.or(file.unix_socket),
            unix_socket_mode: self.unix_socket_mode.or(file.unix_socket_mode),
            unix_socket_gid: self.unix_socket_gid.or(file.unix_socket_gid),
            database: self.database.or(file.database),
            database_journal: self.database_journal.or(file.database_journal),
            data_dir: self.data_dir.or(file.data_dir),
            firecracker: self.firecracker.or(file.firecracker),
            session_ttl: self.session_ttl.or(file.session_ttl),
            session_max_lifetime: self.session_max_lifetime.or(file.session_max_lifetime),
            api_token_max_ttl: self.api_token_max_ttl.or(file.api_token_max_ttl),
            oidc_issuer: self.oidc_issuer.or(file.oidc_issuer),
            oidc_client_id: self.oidc_client_id.or(file.oidc_client_id),
            log_path: self.log_path.or(file.log_path),
            log_format: self.log_format.or(file.log_format),
            log_slow_query_ms: self.log_slow_query_ms.or(file.log_slow_query_ms),
            log_slow_outbound_ms: self.log_slow_outbound_ms.or(file.log_slow_outbound_ms),
            tracing_overrides: self.tracing_overrides.or(file.tracing_overrides),
        }
    }
}
