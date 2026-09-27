use firemage_wire::{FailedResource, ManifestApplied};

/// An apply that stopped: the cause, what landed before it and the resource at fault.
/// The applied part is boxed to keep the error variant small.
#[derive(Debug)]
pub struct ApplyError {
    pub source: anyhow::Error,
    pub applied: Box<ManifestApplied>,
    pub failed: Option<FailedResource>,
}
impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.failed {
            Some(at) => write!(f, "{} {}: {:#}", at.section, at.key, self.source),
            None => write!(f, "{:#}", self.source),
        }
    }
}
impl std::error::Error for ApplyError {}

/// One section's failure before it is joined with the applied part.
pub(crate) struct Failure {
    pub key: Option<String>,
    pub source: anyhow::Error,
}
impl Failure {
    pub fn into_error(self, section: &str, applied: ManifestApplied) -> ApplyError {
        ApplyError {
            source: self.source,
            applied: Box::new(applied),
            failed: self.key.map(|key| FailedResource {
                section: section.into(),
                key,
            }),
        }
    }
}
impl From<anyhow::Error> for Failure {
    fn from(source: anyhow::Error) -> Self {
        Self { key: None, source }
    }
}
/// `map_err` adapter naming the entry that failed.
pub(crate) fn at(key: &str) -> impl FnOnce(anyhow::Error) -> Failure + '_ {
    move |source| Failure {
        key: Some(key.into()),
        source,
    }
}
