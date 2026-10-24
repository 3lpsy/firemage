use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceLimits {
    pub max_connections: u32,
    pub max_connections_per_client: u32,
    pub max_pending_connects: u32,
    pub connect_timeout_secs: u32,
    pub handshake_timeout_secs: u32,
    pub idle_timeout_secs: u32,
    pub max_bytes_per_second: u64,
    pub max_header_bytes: u32,
    pub max_udp_associations: u32,
    pub udp_idle_timeout_secs: u32,
    pub max_udp_datagram_bytes: u32,
    pub udp_amplification_ratio: u32,
}
impl Default for ServiceLimits {
    fn default() -> Self {
        Self {
            max_connections: 128,
            max_connections_per_client: 32,
            max_pending_connects: 16,
            connect_timeout_secs: 10,
            handshake_timeout_secs: 10,
            idle_timeout_secs: 300,
            max_bytes_per_second: 16 * 1024 * 1024,
            max_header_bytes: 32768,
            max_udp_associations: 128,
            udp_idle_timeout_secs: 30,
            max_udp_datagram_bytes: 16384,
            udp_amplification_ratio: 8,
        }
    }
}
impl ServiceLimits {
    pub fn ensure_valid(&self) -> Result<(), String> {
        let values = [
            (self.max_connections, 1, 4096),
            (self.max_connections_per_client, 1, self.max_connections),
            (self.max_pending_connects, 1, self.max_connections),
            (self.connect_timeout_secs, 1, 60),
            (self.handshake_timeout_secs, 1, 60),
            (self.idle_timeout_secs, 1, 86400),
            (self.max_header_bytes, 8192, 65536),
            (self.max_udp_associations, 1, 4096),
            (self.udp_idle_timeout_secs, 1, 300),
            (self.max_udp_datagram_bytes, 1, 65507),
            (self.udp_amplification_ratio, 1, 32),
        ];
        if values.into_iter().any(|(v, min, max)| v < min || v > max)
            || !(1024..=1024 * 1024 * 1024).contains(&self.max_bytes_per_second)
        {
            return Err("service limits exceed supported bounds".into());
        }
        Ok(())
    }
    pub fn ensure_within(&self, cap: &Self) -> Result<(), String> {
        self.ensure_valid()?;
        cap.ensure_valid()?;
        if self.max_connections > cap.max_connections
            || self.max_connections_per_client > cap.max_connections_per_client
            || self.max_pending_connects > cap.max_pending_connects
            || self.max_bytes_per_second > cap.max_bytes_per_second
            || self.max_header_bytes > cap.max_header_bytes
            || self.max_udp_associations > cap.max_udp_associations
            || self.max_udp_datagram_bytes > cap.max_udp_datagram_bytes
            || self.udp_amplification_ratio > cap.udp_amplification_ratio
            || self.connect_timeout_secs > cap.connect_timeout_secs
            || self.handshake_timeout_secs > cap.handshake_timeout_secs
            || self.idle_timeout_secs > cap.idle_timeout_secs
            || self.udp_idle_timeout_secs > cap.udp_idle_timeout_secs
        {
            return Err("service limits exceed host grants".into());
        }
        Ok(())
    }
}
