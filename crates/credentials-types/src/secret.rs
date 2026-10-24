use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VaultKvEngine {
    V1,
    V2,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultKvSource {
    pub provider: String,
    pub engine: VaultKvEngine,
    pub mount: String,
    pub path: String,
    pub field: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SecretSource {
    #[default]
    Stored,
    VaultKv(VaultKvSource),
}

impl VaultKvSource {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.provider.is_empty()
            || self.provider.len() > 128
            || self.provider.trim() != self.provider
            || self.provider.chars().any(char::is_control)
        {
            return Err("invalid Vault provider reference".into());
        }
        for (name, path) in [("mount", &self.mount), ("path", &self.path)] {
            if path.is_empty()
                || path.len() > 1024
                || path.split('/').any(|part| {
                    part.is_empty()
                        || matches!(part, "." | "..")
                        || part.chars().any(char::is_control)
                        || part.contains(['?', '#', '%', '\\'])
                })
            {
                return Err(format!(
                    "Vault {name} requires nonempty path segments without traversal or escapes"
                ));
            }
        }
        if self.field.is_empty()
            || self.field.len() > 256
            || self.field.chars().any(char::is_control)
        {
            return Err("invalid Vault string field".into());
        }
        if self.version == Some(0) || self.engine == VaultKvEngine::V1 && self.version.is_some() {
            return Err("only KV v2 supports a positive version".into());
        }
        Ok(())
    }
}

impl SecretSource {
    pub fn ensure_valid(&self) -> Result<(), String> {
        match self {
            Self::Stored => Ok(()),
            Self::VaultKv(source) => source.ensure_valid(),
        }
    }
}
