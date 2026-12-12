use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CredentialWorkerPolicy {
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub max_workers_per_vm: usize,
}
impl Default for CredentialWorkerPolicy {
    fn default() -> Self {
        Self {
            uid: None,
            gid: None,
            max_workers_per_vm: 8,
        }
    }
}
impl CredentialWorkerPolicy {
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            self.uid.is_some() == self.gid.is_some() && self.uid != Some(0) && self.gid != Some(0),
            "credential workers require non-root uid and gid together"
        );
        firemage_errors::ensure_valid!(
            (1..=32).contains(&self.max_workers_per_vm),
            "credential workers per VM must be 1 to 32"
        );
        Ok(())
    }
}
