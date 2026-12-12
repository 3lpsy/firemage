use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Limits {
    pub max_entries: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_baseline_revisions: u64,
    pub max_frame_bytes: usize,
    pub max_streams: usize,
    pub max_bytes_per_second: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 100_000,
            max_file_bytes: 4 * 1024 * 1024 * 1024,
            max_total_bytes: 32 * 1024 * 1024 * 1024,
            max_baseline_revisions: 256,
            max_frame_bytes: 1024 * 1024,
            max_streams: 8,
            max_bytes_per_second: 64 * 1024 * 1024,
        }
    }
}

impl Limits {
    pub fn operation_timeout(&self) -> std::time::Duration {
        let bytes = self.max_total_bytes.saturating_mul(8);
        std::time::Duration::from_secs(
            300 + (self.max_entries as u64).saturating_mul(2)
                + bytes / self.max_bytes_per_second.max(1),
        )
    }
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.max_bytes_per_second < 64 * 1024
            || self.max_bytes_per_second > 1024 * 1024 * 1024
            || self.max_entries == 0
            || self.max_entries > 1_000_000
            || self.max_file_bytes == 0
            || self.max_file_bytes > 16 * 1024 * 1024 * 1024 * 1024
            || self.max_total_bytes > 128 * 1024 * 1024 * 1024 * 1024
            || self.max_baseline_revisions == 0
            || self.max_baseline_revisions > 100_000
            || self.max_total_bytes < self.max_file_bytes
            || self.max_frame_bytes < 4096
            || self.max_frame_bytes > 1024 * 1024
            || self.max_streams == 0
            || self.max_streams > 64
        {
            return Err("invalid mount resource limits".into());
        }
        Ok(())
    }
}

// Accept persisted pre-upgrade limits while discarding the removed archive settings.
impl<'de> Deserialize<'de> for Limits {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Stored {
            max_entries: usize,
            max_file_bytes: u64,
            max_total_bytes: u64,
            max_baseline_revisions: u64,
            max_frame_bytes: usize,
            max_streams: usize,
            max_bytes_per_second: u64,
            #[serde(rename = "max_history_bytes")]
            _legacy_bytes: Option<serde::de::IgnoredAny>,
            #[serde(rename = "max_history_revisions")]
            _legacy_revisions: Option<serde::de::IgnoredAny>,
        }
        impl Default for Stored {
            fn default() -> Self {
                let limits = Limits::default();
                Self {
                    max_entries: limits.max_entries,
                    max_file_bytes: limits.max_file_bytes,
                    max_total_bytes: limits.max_total_bytes,
                    max_baseline_revisions: limits.max_baseline_revisions,
                    max_frame_bytes: limits.max_frame_bytes,
                    max_streams: limits.max_streams,
                    max_bytes_per_second: limits.max_bytes_per_second,
                    _legacy_bytes: None,
                    _legacy_revisions: None,
                }
            }
        }
        let stored = Stored::deserialize(deserializer)?;
        Ok(Self {
            max_entries: stored.max_entries,
            max_file_bytes: stored.max_file_bytes,
            max_total_bytes: stored.max_total_bytes,
            max_baseline_revisions: stored.max_baseline_revisions,
            max_frame_bytes: stored.max_frame_bytes,
            max_streams: stored.max_streams,
            max_bytes_per_second: stored.max_bytes_per_second,
        })
    }
}
