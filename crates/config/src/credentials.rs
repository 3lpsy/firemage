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
        anyhow::ensure!(
            self.uid.is_some() == self.gid.is_some() && self.uid != Some(0) && self.gid != Some(0),
            "credential workers require non-root uid and gid together"
        );
        anyhow::ensure!(
            (1..=32).contains(&self.max_workers_per_vm),
            "credential workers per VM must be 1 to 32"
        );
        Ok(())
    }
}
pub(crate) fn parse(value: &str) -> Result<CredentialWorkerPolicy, String> {
    let policy: CredentialWorkerPolicy = toml::from_str(value)
        .map_err(|_| "credential-workers requires TOML policy fields".to_owned())?;
    policy.validate().map_err(|error| error.to_string())?;
    Ok(policy)
}
