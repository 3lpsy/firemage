use crate::backend::Backend;
use firemage_wire::{ManifestApplied, ManifestApply, ManifestPreflight};

const NEEDS_SERVER: &str =
    "manifest apply needs a server; use `direct -d DIR apply MANIFEST` for a data directory";

impl Backend {
    /// `POST /v1/manifests/apply`; a data directory applies in-process with `direct apply`.
    pub async fn apply_manifest(&self, input: &ManifestApply) -> anyhow::Result<ManifestApplied> {
        match self {
            Self::Remote(client) => client.post("/v1/manifests/apply", input).await,
            Self::Direct(_) => anyhow::bail!(NEEDS_SERVER),
        }
    }
    /// `POST /v1/manifests/preflight`: the server's reference checks, before the CLI writes.
    pub async fn preflight_manifest(&self, input: &ManifestPreflight) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => client.post("/v1/manifests/preflight", input).await,
            Self::Direct(_) => anyhow::bail!(NEEDS_SERVER),
        }
    }
}
