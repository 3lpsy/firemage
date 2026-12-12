use std::path::PathBuf;

#[derive(clap::Args, Debug, Clone, Default)]
pub struct ServerArgs {
    /// Runtime-only server tracing as TOML; exporter credentials stay in a private header file.
    #[arg(long, env = "FIREMAGE_TELEMETRY", hide_env_values = true, value_parser = crate::parsers::telemetry)]
    pub telemetry: Option<firemage_config::Telemetry>,
    #[arg(long, env = "FIREMAGE_UPDATER", value_parser = crate::parsers::updater)]
    pub updater: Option<firemage_config::Updater>,
    /// Browser RUM for the web UI, as a TOML table; off unless enabled. Changes require a daemon restart.
    #[arg(long, env = "FIREMAGE_RUM", value_parser = crate::parsers::rum)]
    pub rum: Option<firemage_config::Rum>,
    #[arg(long, env = "FIREMAGE_CREDENTIAL_WORKERS", value_parser = crate::parsers::credentials)]
    pub credential_workers: Option<firemage_config::CredentialWorkerPolicy>,
    /// Optional host hardware services. Changes require a daemon restart.
    #[arg(long, env = "FIREMAGE_HARDWARE", value_parser = crate::parsers::hardware)]
    pub hardware: Option<firemage_config::HardwareHost>,
    /// Exact owner-scoped host socket grants. Changes require a daemon restart.
    #[arg(long, env = "FIREMAGE_UNIX_TUNNEL_GRANTS", value_parser = crate::parsers::unix_tunnels)]
    pub unix_tunnel_grants: Option<firemage_config::UnixTunnelGrants>,
    #[arg(long, env = "FIREMAGE_SERVICE_MAP_POLICY", value_parser = crate::parsers::service_map_policy)]
    pub service_map_policy: Option<firemage_config::ServiceMapHostPolicy>,
    #[arg(long, env = "FIREMAGE_MOUNT_POLICY", value_parser = crate::parsers::mount_policy)]
    pub mount_policy: Option<firemage_config::MountHostPolicy>,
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
    #[arg(long, env = "FIREMAGE_EXTRACTION_ISOLATION")]
    pub extraction_isolation: Option<firemage_wire::ExtractionIsolation>,
    /// Hosts or `*` globs that server-side disk, registry, kernel and asset downloads may
    /// reach on private addresses.
    #[arg(long, env = "FIREMAGE_OUTBOUND_PRIVATE_HOSTS", value_delimiter = ',')]
    pub outbound_private_hosts: Option<Vec<String>>,
    /// Host-authorized owner/proxy/hostname grants for remotely resolving resource destinations.
    #[arg(long, env = "FIREMAGE_OUTBOUND_DNS_DELEGATIONS", value_parser = crate::parsers::dns_delegation)]
    pub outbound_dns_delegations: Option<Vec<firemage_config::OutboundDnsDelegation>>,
    /// Host-authorized separate UDP relay networks for an owner's SOCKS5 proxy.
    #[arg(long, env = "FIREMAGE_SOCKS_UDP_RELAY_GRANTS", value_parser = crate::parsers::socks)]
    pub socks_udp_relay_grants: Option<Vec<firemage_config::SocksUdpRelayGrant>>,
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
    /// Rotated serial segments kept per run or Persistent VM; rotation deletes the oldest.
    #[arg(long, env = "FIREMAGE_SERIAL_MAX_SEGMENTS")]
    pub serial_max_segments: Option<u64>,
    /// Shared OCI layer cache size kept between pulls; 0 keeps nothing. Requires a restart.
    #[arg(long, env = "FIREMAGE_OCI_CACHE_MAX_BYTES")]
    pub oci_cache_max_bytes: Option<u64>,
    #[arg(long, env = "FIREMAGE_PUBLIC_URL")]
    pub public_url: Option<String>,
    #[arg(long, env = "FIREMAGE_OIDC_CLIENT_SECRET", hide_env_values = true)]
    pub oidc_client_secret: Option<firemage_config::Secret<String>>,
    #[arg(long, env = "FIREMAGE_OIDC_CA_CERT")]
    pub oidc_ca_cert: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_OIDC_OUTBOUND", value_parser = crate::parsers::oidc)]
    pub oidc_outbound: Option<firemage_config::OidcOutbound>,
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
    /// `delete` (default) or `wal`; WAL adds read-only connections. Requires a restart.
    #[arg(long, env = "FIREMAGE_DATABASE_JOURNAL")]
    pub database_journal: Option<firemage_wire::DatabaseJournal>,
    #[arg(short = 'd', long, env = "FIREMAGE_DATA_DIR")]
    pub data_dir: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_FIRECRACKER")]
    pub firecracker: Option<PathBuf>,
    /// A CLI session's lifetime, and how long a browser session lasts without activity.
    #[arg(long, env = "FIREMAGE_SESSION_TTL")]
    pub session_ttl: Option<u64>,
    /// Longest a browser session lasts however active it stays. Requires a restart.
    #[arg(long, env = "FIREMAGE_SESSION_MAX_LIFETIME")]
    pub session_max_lifetime: Option<u64>,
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
    pub log_format: Option<LogFormatArg>,
    /// A database statement at least this slow logs a warning; 0 turns it off.
    #[arg(long, env = "FIREMAGE_LOG_SLOW_QUERY_MS")]
    pub log_slow_query_ms: Option<u64>,
    /// An outbound call at least this slow logs `slow outbound call`; 0 turns it off.
    #[arg(long, env = "FIREMAGE_LOG_SLOW_OUTBOUND_MS")]
    pub log_slow_outbound_ms: Option<u64>,
    #[command(flatten)]
    pub tracing: crate::TracingArgs,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum LogFormatArg {
    Text,
    Json,
}

impl ServerArgs {
    pub fn into_settings(self) -> firemage_config::Server {
        firemage_config::Server {
            telemetry: self.telemetry,
            updater: self.updater,
            rum: self.rum,
            credential_workers: self.credential_workers,
            hardware: self.hardware,
            unix_tunnel_grants: self.unix_tunnel_grants,
            service_map_policy: self.service_map_policy,
            mount_policy: self.mount_policy,
            firemage_guest_bin_path: self.firemage_guest_bin_path,
            snapshot_dir: self.snapshot_dir,
            snapshot_max_bytes: self.snapshot_max_bytes,
            asset_dir: self.asset_dir,
            asset_max_bytes: self.asset_max_bytes,
            kernel_dir: self.kernel_dir,
            local_asset_roots: self.local_asset_roots,
            external_socket_roots: self.external_socket_roots,
            jailer: self.jailer,
            jailer_uid_base: self.jailer_uid_base,
            jailer_uid_count: self.jailer_uid_count,
            jailer_cgroup_parent: self.jailer_cgroup_parent,
            allow_trusted_vms: self.allow_trusted_vms,
            allow_external_vms: self.allow_external_vms,
            allow_unrestricted_raw_api: self.allow_unrestricted_raw_api,
            extraction_isolation: self.extraction_isolation,
            outbound_private_hosts: self.outbound_private_hosts,
            outbound_dns_delegations: self.outbound_dns_delegations,
            socks_udp_relay_grants: self.socks_udp_relay_grants,
            network_route_table: self.network_route_table,
            network_rule_priority: self.network_rule_priority,
            network_max_rows: self.network_max_rows,
            network_pcap_max_bytes: self.network_pcap_max_bytes,
            network_pcap_full: self.network_pcap_full,
            serial_max_bytes: self.serial_max_bytes,
            serial_max_segments: self.serial_max_segments,
            oci_cache_max_bytes: self.oci_cache_max_bytes,
            public_url: self.public_url,
            oidc_client_secret: self.oidc_client_secret,
            oidc_ca_cert: self.oidc_ca_cert,
            oidc_outbound: self.oidc_outbound,
            webui_dir: self.webui_dir,
            firecracker_args: self.firecracker_args,
            tls_cert: self.tls_cert,
            tls_key: self.tls_key,
            listen: self.listen,
            unix_socket: self.unix_socket,
            unix_socket_mode: self.unix_socket_mode,
            unix_socket_gid: self.unix_socket_gid,
            database: self.database,
            database_journal: self.database_journal,
            data_dir: self.data_dir,
            firecracker: self.firecracker,
            session_ttl: self.session_ttl,
            session_max_lifetime: self.session_max_lifetime,
            api_token_max_ttl: self.api_token_max_ttl,
            oidc_issuer: self.oidc_issuer,
            oidc_client_id: self.oidc_client_id,
            log_path: self.log_path,
            log_format: self.log_format.map(|format| match format {
                LogFormatArg::Text => firemage_config::LogFormat::Text,
                LogFormatArg::Json => firemage_config::LogFormat::Json,
            }),
            log_slow_query_ms: self.log_slow_query_ms,
            log_slow_outbound_ms: self.log_slow_outbound_ms,
            tracing_overrides: self.tracing.into(),
            ..Default::default()
        }
    }
}
