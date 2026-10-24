use crate::Server;

impl Server {
    /// Longest lifetime a new API token may have, in seconds (default 365 days).
    pub fn api_token_max_ttl(&self) -> anyhow::Result<i64> {
        let ttl = self.api_token_max_ttl.unwrap_or(31_536_000);
        anyhow::ensure!(
            (60..=315_360_000).contains(&ttl),
            "API token max TTL must be 60-315360000 seconds"
        );
        Ok(ttl as i64)
    }
}
