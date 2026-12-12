use crate::Server;

impl Server {
    /// Bounds of the numeric host limits: routing, monitoring, logs and caches.
    pub(crate) fn validate_limits(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            !matches!(self.network_route_table(), 0 | 253 | 254 | 255),
            "network_route_table must exclude Linux built-in tables 0, 253, 254 and 255"
        );
        firemage_errors::ensure_valid!(
            (1..=32_765).contains(&self.network_rule_priority()),
            "network_rule_priority must be 1-32765"
        );
        firemage_errors::ensure_valid!(
            (1_000..=10_000_000).contains(&self.network_max_rows()),
            "network_max_rows must be 1000-10000000"
        );
        firemage_errors::ensure_valid!(
            self.log_slow_query_ms() <= 3_600_000 && self.log_slow_outbound_ms() <= 3_600_000,
            "log_slow_query_ms and log_slow_outbound_ms must be 0-3600000"
        );
        firemage_errors::ensure_valid!(
            (1024 * 1024..=64 * 1024 * 1024 * 1024).contains(&self.network_pcap_max_bytes()),
            "network_pcap_max_bytes must be 1 MiB-64 GiB"
        );
        firemage_errors::ensure_valid!(
            (1024 * 1024..=64 * 1024 * 1024 * 1024).contains(&self.serial_max_bytes()),
            "serial_max_bytes must be 1 MiB-64 GiB"
        );
        firemage_errors::ensure_valid!(
            (1..=1024).contains(&self.serial_max_segments()),
            "serial_max_segments must be 1-1024"
        );
        firemage_errors::ensure_valid!(
            self.oci_cache_max_bytes() <= 16 * 1024 * 1024 * 1024 * 1024,
            "oci_cache_max_bytes must be at most 16 TiB"
        );
        Ok(())
    }
}
