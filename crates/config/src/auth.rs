use crate::Server;

impl Server {
    /// Longest lifetime a new API token may have, in seconds (default 365 days).
    pub fn api_token_max_ttl(&self) -> anyhow::Result<i64> {
        let ttl = self.api_token_max_ttl.unwrap_or(31_536_000);
        firemage_errors::ensure_valid!(
            (60..=315_360_000).contains(&ttl),
            "API token max TTL must be 60-315360000 seconds"
        );
        Ok(ttl as i64)
    }

    /// Longest a browser session lasts from sign-in, however active, in seconds (default 30 days).
    pub fn session_max_lifetime(&self) -> anyhow::Result<i64> {
        let lifetime = self.session_max_lifetime.unwrap_or(2_592_000);
        firemage_errors::ensure_valid!(
            (60..=31_536_000).contains(&lifetime),
            "session max lifetime must be 60-31536000 seconds"
        );
        Ok(lifetime as i64)
    }
}
