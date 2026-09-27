use crate::backend::Backend;
use firemage_wire::{ManifestApplied, ManifestApply};

impl Backend {
    /// `POST /v1/manifests/apply`; a data directory applies in-process with `direct apply`.
    pub async fn apply_manifest(&self, input: &ManifestApply) -> anyhow::Result<ManifestApplied> {
        match self {
            Self::Remote(client) => client.post("/v1/manifests/apply", input).await,
            Self::Direct(_) => anyhow::bail!(
                "manifest apply needs a server; use `direct -d DIR apply MANIFEST` for a data directory"
            ),
        }
    }
}
