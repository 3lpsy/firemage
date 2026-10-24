use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountRetryRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_generation: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MountRetryOperation {
    pub id: String,
    pub vm_id: String,
    pub mount_id: String,
    pub run_token: String,
    pub binding_generation: u64,
}
