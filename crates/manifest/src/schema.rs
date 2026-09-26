use firemage_wire::{
    EgressPolicy, NetworkSpec, RunOverrides, UpstreamProxyInput, VmConfigDocument,
};
use serde::{Deserialize, Serialize};

/// Everything a `direct` data directory is built from. Section names mirror the CLI
/// resources; secrets carry environment variable names, never values.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kernels: Vec<KernelEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<AssetEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<Entry<NetworkSpec>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub upstream_proxies: Vec<Entry<UpstreamProxyInput>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub egress: Vec<Entry<PolicyEntry>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<SecretEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vms: Vec<VmEntry>,
}
impl Manifest {
    pub fn new() -> Self {
        Self {
            version: 1,
            ..Default::default()
        }
    }
}

/// A relative path inside the manifest directory: no `..`, no absolute, no NUL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);
impl RelPath {
    pub fn new(value: impl Into<String>) -> anyhow::Result<Self> {
        let value: String = value.into();
        let path = std::path::Path::new(&value);
        anyhow::ensure!(
            !value.is_empty()
                && value.len() <= 4096
                && !value.contains('\0')
                && path.is_relative()
                && path
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
            "manifest paths must be relative, inside the manifest directory and without traversal: {value:?}"
        );
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Canonical location under `base`; the file must exist and stay inside the directory.
    pub fn resolve(&self, base: &std::path::Path) -> anyhow::Result<std::path::PathBuf> {
        let base = std::fs::canonicalize(base)?;
        let path = std::fs::canonicalize(base.join(&self.0))
            .map_err(|error| anyhow::anyhow!("{}: {error}", self.0))?;
        anyhow::ensure!(
            path.starts_with(&base) && path.is_file(),
            "{} must be a regular file inside the manifest directory",
            self.0
        );
        Ok(path)
    }
}
impl TryFrom<String> for RelPath {
    type Error = anyhow::Error;
    fn try_from(value: String) -> anyhow::Result<Self> {
        Self::new(value)
    }
}
impl From<RelPath> for String {
    fn from(value: RelPath) -> String {
        value.0
    }
}

/// An inline definition or a reference to a TOML file holding one.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Entry<T> {
    File { file: RelPath },
    Inline(T),
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Entry<T> {
    // A table whose only key is `file` is a reference; anything else must parse as `T`, and
    // its own error is reported instead of an opaque untagged-enum failure.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = toml::Value::deserialize(deserializer)?;
        if let toml::Value::Table(table) = &value
            && table.len() == 1
            && let Some(toml::Value::String(file)) = table.get("file")
        {
            return RelPath::new(file.clone())
                .map(|file| Entry::File { file })
                .map_err(serde::de::Error::custom);
        }
        T::deserialize(value)
            .map(Entry::Inline)
            .map_err(serde::de::Error::custom)
    }
}

/// A kernel uploaded from `file` or imported from `url`; exactly one of the two.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KernelEntry {
    pub name: String,
    pub alias: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetEntry {
    pub alias: String,
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// An egress policy naming its upstream proxy by alias instead of id.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyEntry {
    pub alias: String,
    pub policy: EgressPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_proxy: Option<String>,
}

/// A vault secret whose value is read from `env` when the manifest is applied.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretEntry {
    pub name: String,
    pub env: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<VmConfigDocument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<Output>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<RunOverrides>,
    /// A shell script next to the manifest, interpolated like the manifest and used as the
    /// run's userdata override; exclusive with `overrides.userdata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userdata_file: Option<RelPath>,
}

/// A guest file copied to the host after the VM stops; missing files fail unless optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// Environment variable names: `[A-Za-z_][A-Za-z0-9_]{0,127}`.
pub fn ensure_env_name(name: &str) -> anyhow::Result<()> {
    let mut chars = name.chars();
    anyhow::ensure!(
        name.len() <= 128
            && chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "environment variable name {name:?} is invalid"
    );
    Ok(())
}
