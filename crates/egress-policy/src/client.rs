use crate::HttpRule;
use anyhow::Result;

/// Most client labels one rule may list.
const MAX_CLIENTS: usize = 16;

/// A client label: 1-32 lower-case letters, digits or hyphens, starting with a letter or digit.
pub fn is_client_label(label: &str) -> bool {
    (1..=32).contains(&label.len())
        && !label.starts_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl HttpRule {
    /// Rules without `clients` match every request; others only the labels they list.
    pub fn is_client_match(&self, client: Option<&str>) -> bool {
        self.clients.is_empty()
            || client.is_some_and(|label| self.clients.iter().any(|c| c == label))
    }

    pub(crate) fn ensure_clients(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            self.clients.len() <= MAX_CLIENTS,
            "at most {MAX_CLIENTS} client labels per rule"
        );
        firemage_errors::ensure_valid!(
            self.clients.iter().all(|label| is_client_label(label)),
            "client labels use 1-32 lower-case letters, digits or hyphens and cannot start with a hyphen"
        );
        Ok(())
    }
}
