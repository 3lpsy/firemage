use std::time::Duration;

/// The upstream sent no response headers inside the rule's budget.
#[derive(Debug)]
pub(crate) struct UpstreamTimeout(pub Duration);
impl std::fmt::Display for UpstreamTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "upstream response timed out after {}s", self.0.as_secs())
    }
}
impl std::error::Error for UpstreamTimeout {}
