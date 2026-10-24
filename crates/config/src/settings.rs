use clap::Args;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Args, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    #[arg(long, env = "FIREMAGE_UPDATER", value_parser = crate::updater::parse)]
    pub updater: Option<crate::Updater>,
    /// Written by the coordinated outbound migration; not a runtime override.
    #[arg(skip)]
    pub outbound_configuration_version: Option<u32>,
    #[arg(long, env = "FIREMAGE_CREDENTIAL_WORKERS", value_parser = crate::credentials::parse)]
    pub credential_workers: Option<crate::CredentialWorkerPolicy>,
    /// Optional host hardware services. Changes require a daemon restart.
    #[arg(long, env = "FIREMAGE_HARDWARE", value_parser = crate::hardware::parse)]
    pub hardware: Option<crate::HardwareHost>,
    /// Exact owner-scoped host socket grants. Changes require a daemon restart.
    #[arg(long, env = "FIREMAGE_UNIX_TUNNEL_GRANTS", value_parser = crate::unix_tunnels::parse)]
    pub unix_tunnel_grants: Option<crate::UnixTunnelGrants>,
    #[arg(long, env = "FIREMAGE_SERVICE_MAP_POLICY", value_parser = crate::svcmap::parse_service_map_policy)]
    pub service_map_policy: Option<crate::ServiceMapHostPolicy>,
    #[arg(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbound_proxy_owner: Option<String>,
    #[arg(long, env = "FIREMAGE_MOUNT_POLICY", value_parser = crate::mounts::parse_mount_policy)]
    pub mount_policy: Option<crate::MountHostPolicy>,
    /// Host-managed override for the guest helper injected during preparation.
    #[arg(long, env = "FIREMAGE_GUEST_BIN_PATH")]
    pub firemage_guest_bin_path: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_SNAPSHOT_DIR")]
    pub snapshot_dir: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_SNAPSHOT_MAX_BYTES")]
    pub snapshot_max_bytes: Option<u64>,
    #[arg(long, env = "FIREMAGE_ASSET_DIR")]
    pub asset_dir: Option<PathBuf>,
    /// Maximum uploaded file size in bytes. Requires a server restart.
    #[arg(long, env = "FIREMAGE_ASSET_MAX_BYTES")]
    pub asset_max_bytes: Option<u64>,
    #[arg(long, env = "FIREMAGE_KERNEL_DIR")]
    pub kernel_dir: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_LOCAL_ASSET_ROOTS", value_delimiter = ',')]
    pub local_asset_roots: Option<Vec<PathBuf>>,
    #[arg(long, env = "FIREMAGE_EXTERNAL_SOCKET_ROOTS", value_delimiter = ',')]
    pub external_socket_roots: Option<Vec<PathBuf>>,
    #[arg(long, env = "FIREMAGE_JAILER")]
    pub jailer: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_JAILER_UID_BASE")]
    pub jailer_uid_base: Option<u32>,
    #[arg(long, env = "FIREMAGE_JAILER_UID_COUNT")]
    pub jailer_uid_count: Option<u32>,
    #[arg(long, env = "FIREMAGE_JAILER_CGROUP_PARENT")]
    pub jailer_cgroup_parent: Option<String>,
    #[arg(long, env = "FIREMAGE_ALLOW_TRUSTED_VMS", num_args = 0..=1, default_missing_value = "true")]
    pub allow_trusted_vms: Option<bool>,
    #[arg(long, env = "FIREMAGE_ALLOW_EXTERNAL_VMS", num_args = 0..=1, default_missing_value = "true")]
    pub allow_external_vms: Option<bool>,
    #[arg(long, env = "FIREMAGE_ALLOW_UNRESTRICTED_RAW_API", num_args = 0..=1, default_missing_value = "true")]
    pub allow_unrestricted_raw_api: Option<bool>,
    /// Sandbox around debugfs for guest disk reads: full (default), namespaces or none.
    #[arg(long, env = "FIREMAGE_EXTRACTION_ISOLATION", value_parser = parse_extraction_isolation)]
    pub extraction_isolation: Option<firemage_wire::ExtractionIsolation>,
    /// Decoded only to plan an offline migration; ordinary startup rejects this field.
    #[arg(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub egress_upstream: Option<firemage_egress_policy::UpstreamProxy>,
    /// Hosts or `*` globs that server-side disk, registry, kernel and asset downloads may
    /// reach on private addresses.
    #[arg(long, env = "FIREMAGE_OUTBOUND_PRIVATE_HOSTS", value_delimiter = ',')]
    pub outbound_private_hosts: Option<Vec<String>>,
    /// Host-authorized owner/proxy/hostname grants for remotely resolving resource destinations.
    #[arg(long, env = "FIREMAGE_OUTBOUND_DNS_DELEGATIONS", value_parser = parse_dns_delegation)]
    pub outbound_dns_delegations: Option<Vec<crate::OutboundDnsDelegation>>,
    /// Host-authorized separate UDP relay networks for an owner's SOCKS5 proxy.
    #[arg(long, env = "FIREMAGE_SOCKS_UDP_RELAY_GRANTS", value_parser = crate::socks::parse)]
    pub socks_udp_relay_grants: Option<Vec<crate::SocksUdpRelayGrant>>,
    /// Numeric routing table for exact managed guest routes. Requires stopped VMs and restart.
    #[arg(long, env = "FIREMAGE_NETWORK_ROUTE_TABLE")]
    pub network_route_table: Option<u32>,
    /// Early policy rule priority for the managed routing table. Requires restart.
    #[arg(long, env = "FIREMAGE_NETWORK_RULE_PRIORITY")]
    pub network_rule_priority: Option<u32>,
    /// Network monitoring rows kept per run or Persistent VM before only totals continue.
    #[arg(long, env = "FIREMAGE_NETWORK_MAX_ROWS")]
    pub network_max_rows: Option<u64>,
    /// Total pcap bytes kept per run or Persistent VM (two-file ring).
    #[arg(long, env = "FIREMAGE_NETWORK_PCAP_MAX_BYTES")]
    pub network_pcap_max_bytes: Option<u64>,
    /// Keep full frame payload in pcap files instead of the first 128 bytes.
    #[arg(long, env = "FIREMAGE_NETWORK_PCAP_FULL", num_args = 0..=1, default_missing_value = "true")]
    pub network_pcap_full: Option<bool>,
    /// Guest serial output per file before it rotates into a numbered segment.
    #[arg(long, env = "FIREMAGE_SERIAL_MAX_BYTES")]
    pub serial_max_bytes: Option<u64>,
    /// Shared OCI layer cache size kept between pulls; 0 keeps nothing. Requires a restart.
    #[arg(long, env = "FIREMAGE_OCI_CACHE_MAX_BYTES")]
    pub oci_cache_max_bytes: Option<u64>,
    #[arg(long, env = "FIREMAGE_PUBLIC_URL")]
    pub public_url: Option<String>,
    #[arg(long, env = "FIREMAGE_OIDC_CLIENT_SECRET", hide_env_values = true)]
    pub oidc_client_secret: Option<crate::Secret<String>>,
    #[arg(long, env = "FIREMAGE_OIDC_CA_CERT")]
    pub oidc_ca_cert: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_OIDC_OUTBOUND", value_parser = crate::oidc::parse)]
    pub oidc_outbound: Option<crate::OidcOutbound>,
    #[arg(long, env = "FIREMAGE_WEBUI_DIR")]
    pub webui_dir: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_FIRECRACKER_ARGS", value_delimiter = ',')]
    pub firecracker_args: Option<Vec<String>>,
    #[arg(long, env = "FIREMAGE_TLS_CERT")]
    pub tls_cert: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_TLS_KEY")]
    pub tls_key: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_LISTEN")]
    pub listen: Option<String>,
    /// Serve HTTP on this Unix socket instead of TCP. Its parent must already exist.
    #[arg(long, env = "FIREMAGE_UNIX_SOCKET")]
    pub unix_socket: Option<PathBuf>,
    /// Octal socket permissions: 0600 (default) or 0660 with an explicit group.
    #[arg(long, env = "FIREMAGE_UNIX_SOCKET_MODE")]
    pub unix_socket_mode: Option<String>,
    /// Numeric group that may connect when socket mode is 0660.
    #[arg(long, env = "FIREMAGE_UNIX_SOCKET_GID")]
    pub unix_socket_gid: Option<u32>,
    #[arg(long, env = "FIREMAGE_DATABASE")]
    pub database: Option<String>,
    #[arg(short = 'd', long, env = "FIREMAGE_DATA_DIR")]
    pub data_dir: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_FIRECRACKER")]
    pub firecracker: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_SESSION_TTL")]
    pub session_ttl: Option<u64>,
    #[arg(long, env = "FIREMAGE_API_TOKEN_MAX_TTL")]
    pub api_token_max_ttl: Option<u64>,
    #[arg(long, env = "FIREMAGE_OIDC_ISSUER")]
    pub oidc_issuer: Option<String>,
    #[arg(long, env = "FIREMAGE_OIDC_CLIENT_ID")]
    pub oidc_client_id: Option<String>,
    /// Also write logs to this file (0600, appended, reopened after rotation). Host-managed.
    #[arg(long, env = "FIREMAGE_LOG_PATH")]
    pub log_path: Option<PathBuf>,
    /// `text` (default) or `json`; the file only, stderr stays text.
    #[arg(long, env = "FIREMAGE_LOG_FORMAT", value_enum)]
    pub log_format: Option<LogFormat>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}
impl Server {
    pub fn merge(self, file: Self) -> Self {
        Self {
            updater: self.updater.or(file.updater),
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
            data_dir: self.data_dir.or(file.data_dir),
            firecracker: self.firecracker.or(file.firecracker),
            session_ttl: self.session_ttl.or(file.session_ttl),
            api_token_max_ttl: self.api_token_max_ttl.or(file.api_token_max_ttl),
            oidc_issuer: self.oidc_issuer.or(file.oidc_issuer),
            oidc_client_id: self.oidc_client_id.or(file.oidc_client_id),
            log_path: self.log_path.or(file.log_path),
            log_format: self.log_format.or(file.log_format),
        }
    }
}

fn parse_extraction_isolation(value: &str) -> Result<firemage_wire::ExtractionIsolation, String> {
    value.parse()
}

pub(crate) fn parse_upstream(value: &str) -> Result<firemage_egress_policy::UpstreamProxy, String> {
    let proxy: firemage_egress_policy::UpstreamProxy = toml::from_str(value)
        .map_err(|_| "egress-upstream requires TOML proxy fields".to_owned())?;
    proxy.validate().map_err(|e| e.to_string())?;
    Ok(proxy)
}

fn parse_dns_delegation(value: &str) -> Result<crate::OutboundDnsDelegation, String> {
    let delegation: crate::OutboundDnsDelegation = toml::from_str(value).map_err(|_| {
        "DNS delegation requires owner or owner_username, proxy or proxy_alias, and hosts TOML fields"
            .to_owned()
    })?;
    crate::grants::ensure_dns_delegation(&delegation).map_err(|error| error.to_string())?;
    Ok(delegation)
}
