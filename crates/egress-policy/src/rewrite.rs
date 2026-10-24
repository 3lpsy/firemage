use crate::HttpRule;
use anyhow::{Result, ensure};

impl HttpRule {
    /// Host the proxy connects to for a request this rule allowed for `requested`.
    pub fn upstream_host(&self, requested: &str) -> String {
        match &self.rewrite_host {
            Some(host) => firemage_network_types::canonical_host(host),
            None => requested.to_owned(),
        }
    }

    pub(crate) fn ensure_rewrite(&self) -> Result<()> {
        let Some(target) = &self.rewrite_host else {
            return Ok(());
        };
        ensure!(self.action.is_allow(), "deny rules cannot rewrite hosts");
        ensure!(
            crate::validation::is_host(&self.host),
            "host rewrites require an exact rule host"
        );
        ensure!(
            crate::validation::is_host(target),
            "rewrite_host must be a hostname or IP address"
        );
        Ok(())
    }
}
