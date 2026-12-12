use crate::{IdentityPurpose, IdentityStatus, ensure_identity_alias, ensure_identity_id};
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityBindingInput {
    pub identity_id: String,
    pub alias: String,
    pub purpose: IdentityPurpose,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshBindingPolicy>,
    #[serde(default)]
    pub configure_git: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshBindingPolicy {
    pub remote_users: Vec<String>,
    pub trust_id: String,
    #[serde(default = "default_true")]
    pub require_host_bound: bool,
}
impl IdentityBindingInput {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure_identity_id(&self.identity_id)?;
        ensure_identity_alias(&self.alias)?;
        firemage_errors::ensure_valid!(
            self.alias != "config",
            "credential binding alias 'config' is reserved for the shared SSH configuration; choose another alias"
        );
        match (self.purpose, &self.ssh) {
            (IdentityPurpose::SshAuth, Some(policy)) => policy.validate()?,
            (IdentityPurpose::SshAuth, None) => {
                return Err(firemage_errors::invalid!(
                    "SSH authentication requires server trust and remote usernames"
                ));
            }
            (_, Some(_)) => {
                return Err(firemage_errors::invalid!(
                    "SSH authentication settings cannot be used with this credential purpose"
                ));
            }
            _ => {}
        }
        firemage_errors::ensure_valid!(
            !self.configure_git || self.purpose == IdentityPurpose::GitSigning,
            "Git setup requires a Git signing credential"
        );
        Ok(())
    }
}
impl SshBindingPolicy {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure_identity_id(&self.trust_id)?;
        firemage_errors::ensure_valid!(
            !self.remote_users.is_empty() && self.remote_users.len() <= 32,
            "choose 1 to 32 remote usernames"
        );
        for user in &self.remote_users {
            firemage_errors::ensure_valid!(
                !user.is_empty()
                    && user.len() <= 64
                    && user
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b)),
                "remote usernames must contain 1 to 64 letters, digits, dots, underscores, hyphens or @"
            );
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityBinding {
    pub id: String,
    pub vm_id: String,
    pub revision: u64,
    #[serde(flatten)]
    pub input: IdentityBindingInput,
    pub identity_alias: String,
    pub fingerprint: String,
    pub status: IdentityStatus,
    pub status_detail: Option<String>,
    pub agent_socket: Option<String>,
    pub public_configuration: Option<String>,
    pub next_retry_at: Option<i64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityBindingsUpdate {
    pub revision: u64,
    pub bindings: Vec<IdentityBindingInput>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmIdentityBindings {
    pub revision: u64,
    pub bindings: Vec<IdentityBinding>,
}
