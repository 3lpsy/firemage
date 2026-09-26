use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One Firecracker API request that preparation applies, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirecrackerCall {
    pub method: String,
    pub path: String,
    pub body: Value,
}
impl FirecrackerCall {
    pub fn put(path: impl Into<String>, body: Value) -> Self {
        Self {
            method: "PUT".into(),
            path: path.into(),
            body,
        }
    }
}
/// Seed disk entry without contents; assets and secrets are named, never expanded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedEntry {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    pub mode: u32,
    pub source: String,
}
/// Resolved launch for a VM: process command line, ordered API calls, seed manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchPlan {
    /// Empty when the definition attaches to an external Firecracker socket.
    pub command: Vec<String>,
    pub calls: Vec<FirecrackerCall>,
    pub seed: Vec<SeedEntry>,
}
