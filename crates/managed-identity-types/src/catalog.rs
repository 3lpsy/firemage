use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityPurpose {
    SshAuth,
    GitSigning,
    HttpsClient,
}
impl IdentityPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SshAuth => "ssh_auth",
            Self::GitSigning => "git_signing",
            Self::HttpsClient => "https_client",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockMode {
    #[default]
    Managed,
    Manual,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityStatus {
    Disabled,
    Locked,
    Ready,
    Expired,
    NotYetValid,
    Invalid,
    Unavailable,
    WaitingForCapacity,
    PendingServerTrust,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateInfo {
    pub kind: String,
    pub subject: String,
    pub issuer: String,
    pub serial: String,
    pub valid_after: i64,
    pub valid_before: i64,
    pub principals: Vec<String>,
    pub critical_options: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicMaterial {
    pub asset_id: String,
    pub sha256: String,
    pub role: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityRevision {
    pub revision: u64,
    pub format_version: u32,
    pub algorithm: String,
    pub fingerprint: String,
    #[serde(default)]
    pub public_key_digest: String,
    pub unlock_mode: UnlockMode,
    pub created_at: i64,
    pub certificate: Option<CertificateInfo>,
    pub public_material: Vec<PublicMaterial>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedIdentity {
    pub id: String,
    pub owner_id: String,
    pub alias: String,
    pub description: String,
    pub purpose: IdentityPurpose,
    pub enabled: bool,
    pub generation: u64,
    pub active: IdentityRevision,
    pub status: IdentityStatus,
    pub status_detail: Option<String>,
    pub vm_count: u64,
    pub last_used_at: Option<i64>,
    pub reused_by: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityEvent {
    pub id: String,
    pub occurred_at: i64,
    pub identity_id: Option<String>,
    pub identity_alias: Option<String>,
    pub vm_id: Option<String>,
    pub run_id: Option<String>,
    pub actor_id: Option<String>,
    pub purpose: Option<IdentityPurpose>,
    pub generation: u64,
    pub action: String,
    pub outcome: String,
    pub reason: String,
    pub message: String,
    pub fingerprint: Option<String>,
    pub remote_user: Option<String>,
    pub host_fingerprint: Option<String>,
    pub require_host_bound: Option<bool>,
    pub destination_verified: bool,
    pub duration_ms: u64,
    pub repeated: u64,
}
