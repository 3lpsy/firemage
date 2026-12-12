use crate::HttpRule;
use anyhow::Result;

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
        firemage_errors::ensure_valid!(self.action.is_allow(), "deny rules cannot rewrite hosts");
        firemage_errors::ensure_valid!(
            crate::validation::is_host(&self.host),
            "host rewrites require an exact rule host"
        );
        firemage_errors::ensure_valid!(
            crate::validation::is_host(target),
            "rewrite_host must be a hostname or IP address"
        );
        Ok(())
    }
}
