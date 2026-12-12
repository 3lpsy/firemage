use serde::{Deserialize, Serialize};

pub const KERNEL_MAX_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Kernel {
    pub name: String,
    pub alias: Option<String>,
    pub size_bytes: u64,
    pub vm_count: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KernelImport {
    #[serde(default)]
    pub reimport: bool,
    pub name: String,
    pub alias: String,
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<crate::OutboundConnection>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KernelAlias {
    pub alias: Option<String>,
}
pub fn ensure_kernel_name(name: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        !name.is_empty()
            && name.len() <= 128
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "kernel name must start with a letter or digit and contain at most 128 letters, digits, dots, underscores or hyphens"
    );
    Ok(())
}
impl KernelAlias {
    pub fn validate(&self) -> anyhow::Result<()> {
        let alias = self
            .alias
            .as_ref()
            .ok_or_else(|| firemage_errors::invalid!("kernel alias is required"))?;
        firemage_errors::ensure_valid!(
            !alias.trim().is_empty()
                && alias.len() <= 128
                && alias.trim() == alias
                && !alias.chars().any(char::is_control),
            "alias must contain 1-128 characters without surrounding whitespace or control characters"
        );
        Ok(())
    }
}

impl KernelImport {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure_kernel_name(&self.name)?;
        firemage_errors::ensure_valid!(
            !self.reimport || self.connection.is_some(),
            "kernel reimport requires an explicit connection owned by its actor"
        );
        KernelAlias {
            alias: Some(self.alias.clone()),
        }
        .validate()?;
        crate::RemoteResourceSource {
            auth: Default::default(),
            git: None,
            resolved_commit: None,
            url: self.url.clone(),
            sha256: (!self.sha256.is_empty()).then(|| self.sha256.clone()),
            connection: self
                .connection
                .clone()
                .unwrap_or_else(crate::OutboundConnection::direct),
        }
        .validate()
    }
}
