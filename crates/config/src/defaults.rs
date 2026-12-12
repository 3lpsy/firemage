use crate::Server;
use std::path::PathBuf;

pub const DEFAULT_LISTEN: &str = "127.0.0.1:9876";
pub const DEFAULT_URL: &str = "http://127.0.0.1:9876";

/// Effective values: each setting with its default applied.
impl Server {
    pub fn mount_policy(&self) -> crate::MountHostPolicy {
        self.mount_policy.clone().unwrap_or_default()
    }
    pub fn snapshot_dir(&self) -> PathBuf {
        self.snapshot_dir
            .clone()
            .unwrap_or_else(|| self.data_dir().join("snapshots"))
    }
    pub fn snapshot_max_bytes(&self) -> u64 {
        self.snapshot_max_bytes.unwrap_or(64 * 1024 * 1024 * 1024)
    }
    pub fn asset_max_bytes(&self) -> u64 {
        self.asset_max_bytes.unwrap_or(1024 * 1024 * 1024)
    }
    pub fn network_route_table(&self) -> u32 {
        self.network_route_table.unwrap_or(61_822)
    }
    pub fn network_rule_priority(&self) -> u32 {
        self.network_rule_priority.unwrap_or(100)
    }
    pub fn network_max_rows(&self) -> u64 {
        self.network_max_rows.unwrap_or(256_000)
    }
    pub fn log_slow_query_ms(&self) -> u64 {
        self.log_slow_query_ms.unwrap_or(200)
    }
    pub fn log_slow_outbound_ms(&self) -> u64 {
        self.log_slow_outbound_ms.unwrap_or(30_000)
    }
    pub fn network_pcap_max_bytes(&self) -> u64 {
        self.network_pcap_max_bytes.unwrap_or(256 * 1024 * 1024)
    }
    pub fn network_pcap_full(&self) -> bool {
        self.network_pcap_full == Some(true)
    }
    pub fn serial_max_bytes(&self) -> u64 {
        self.serial_max_bytes.unwrap_or(32 * 1024 * 1024)
    }
    pub fn serial_max_segments(&self) -> u64 {
        self.serial_max_segments.unwrap_or(8)
    }
    pub fn oci_cache_max_bytes(&self) -> u64 {
        self.oci_cache_max_bytes.unwrap_or(32 * 1024 * 1024 * 1024)
    }
    pub fn extraction_isolation(&self) -> firemage_wire::ExtractionIsolation {
        self.extraction_isolation.unwrap_or_default()
    }
    /// Reserve 128 MiB for inline files and generated guest configuration.
    pub fn seed_max_bytes(&self) -> u64 {
        self.asset_max_bytes().saturating_add(128 * 1024 * 1024)
    }
    pub fn asset_dir(&self) -> PathBuf {
        self.asset_dir
            .clone()
            .unwrap_or_else(|| "/var/lib/firemage/assets/files".into())
    }
    pub fn kernel_dir(&self) -> PathBuf {
        self.kernel_dir
            .clone()
            .unwrap_or_else(|| "/var/lib/firemage/kernels".into())
    }
    pub fn database_journal(&self) -> firemage_wire::DatabaseJournal {
        self.database_journal.unwrap_or_default()
    }
    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.clone().unwrap_or_else(|| "data".into())
    }
    pub fn database(&self) -> String {
        self.database.clone().unwrap_or_else(|| {
            format!(
                "sqlite://{}/firemage.db?mode=rwc",
                self.data_dir().display()
            )
        })
    }
    pub fn session_ttl(&self) -> anyhow::Result<i64> {
        let ttl = self.session_ttl.unwrap_or(86400);
        firemage_errors::ensure_valid!(
            (60..=2_592_000).contains(&ttl),
            "session TTL must be 60-2592000 seconds"
        );
        Ok(ttl as i64)
    }
}
