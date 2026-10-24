use sha2::{Digest, Sha256};
use url::Url;

/// Where cached content came from: one registry repository reached under one trust anchor.
/// A pull reuses only blobs its own source served, so another repository or CA downloads again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    key: String,
    name: String,
}

impl Source {
    pub(crate) fn new(origin: &Url, repository: &str, ca_pem: Option<&str>) -> Self {
        let anchor = Sha256::digest(ca_pem.unwrap_or_default().as_bytes());
        let mut hash = Sha256::new();
        hash.update(origin.as_str().as_bytes());
        hash.update(b"\n");
        hash.update(repository.as_bytes());
        hash.update(b"\n");
        hash.update(anchor);
        let host = origin.host_str().unwrap_or_default();
        let name = match origin.port() {
            Some(port) => format!("{host}:{port}/{repository}"),
            None => format!("{host}/{repository}"),
        };
        Self {
            key: format!("{:x}", hash.finalize()),
            name,
        }
    }
    pub(crate) fn with_scope(mut self, scope: &str) -> Self {
        if !scope.is_empty() {
            self.key = format!("{:x}", Sha256::digest(format!("{}\n{scope}", self.key)));
        }
        self
    }
    /// 64 lowercase hex characters; the marker file name.
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
    /// `host[:port]/repository`, for display only.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}
