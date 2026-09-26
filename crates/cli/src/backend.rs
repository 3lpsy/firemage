use firemage_engine::Engine;
use firemage_runtime::Runtime;

/// Where a resource verb runs: over the authenticated API, or in-process against an opened
/// data directory. Every `<resource>/backend.rs` matches on this once per verb.
pub enum Backend {
    Remote(firemage_client::Client),
    Direct(Box<DirectBackend>),
}

pub struct DirectBackend {
    pub engine: Engine,
    pub owner: String,
}
impl DirectBackend {
    pub fn runtime(&self) -> &Runtime {
        &self.engine.runtime
    }
    /// Same activity labels the server writes, under the fixed direct actor.
    pub async fn record(&self, action: &str, resource: &str) -> anyhow::Result<()> {
        firemage_queries::record_activity(
            &self.runtime().db,
            &self.owner,
            firemage_queries::DIRECT_OWNER_NAME,
            action,
            resource,
        )
        .await
    }
}

impl Backend {
    /// The API client, or an error naming the verb that only a server can run.
    pub fn remote_only(&self, verb: &str) -> anyhow::Result<&firemage_client::Client> {
        match self {
            Self::Remote(client) => Ok(client),
            Self::Direct(_) => {
                anyhow::bail!("{verb} needs a running server; it is not available in direct mode")
            }
        }
    }
    pub fn direct(&self) -> Option<&DirectBackend> {
        match self {
            Self::Direct(direct) => Some(direct),
            Self::Remote(_) => None,
        }
    }
}
