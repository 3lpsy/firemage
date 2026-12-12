use super::VmSpec;

/// Largest `keep_latest`; History lists every kept run without paging.
pub const MAX_KEEP_LATEST: u32 = 1000;

impl VmSpec {
    /// Finished runs a Job keeps, newest first; `None` keeps every run.
    pub fn retained_runs(&self) -> Option<u32> {
        self.keep_latest.filter(|_| self.kind().is_job())
    }
    /// The newest run always survives, so 0 is refused rather than read as "keep none".
    pub(crate) fn ensure_keep_latest(&self) -> anyhow::Result<()> {
        let Some(keep) = self.keep_latest else {
            return Ok(());
        };
        firemage_errors::ensure_valid!(self.kind().is_job(), "keep_latest applies only to Job VMs");
        firemage_errors::ensure_valid!(
            (1..=MAX_KEEP_LATEST).contains(&keep),
            "keep_latest must be 1-{MAX_KEEP_LATEST}"
        );
        Ok(())
    }
}
