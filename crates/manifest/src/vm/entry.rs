use crate::{Output, RelPath};
use firemage_wire::{RunOverrides, VmConfigDocument};
use serde::{Deserialize, Serialize};

/// One `[[vms]]` entry: a whole document in `file` or `config`, or a partial `base` that
/// `config` refines and `append` extends.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<VmConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append: Option<toml::Table>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<Output>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<RunOverrides>,
    /// A shell script next to the manifest, interpolated like the manifest and used as the
    /// run's userdata override; exclusive with `overrides.userdata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userdata_file: Option<RelPath>,
}

/// An inline VM document: typed when the entry has no `base` (`parse` types it from the
/// text so errors keep TOML positions), a partial table merged over the base otherwise.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum VmConfig {
    Document(Box<VmConfigDocument>),
    Partial(toml::Table),
}
impl<'de> Deserialize<'de> for VmConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        toml::Table::deserialize(deserializer).map(Self::Partial)
    }
}

impl VmConfig {
    /// `vm.name`, present on every complete document and required next to `base`.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Document(document) => Some(&document.vm.name),
            Self::Partial(table) => table.get("vm")?.get("name")?.as_str(),
        }
    }
    pub(crate) fn document(&self) -> anyhow::Result<VmConfigDocument> {
        match self {
            Self::Document(document) => Ok((**document).clone()),
            Self::Partial(table) => Ok(VmConfigDocument::deserialize(toml::Value::Table(
                table.clone(),
            ))?),
        }
    }
    pub(crate) fn table(&self) -> anyhow::Result<toml::Table> {
        match self {
            Self::Document(document) => Ok(toml::Table::try_from(document)?),
            Self::Partial(table) => Ok(table.clone()),
        }
    }
}

impl VmEntry {
    /// The edit key: the referenced file, else `config.vm.name`.
    pub fn key(&self) -> Option<&str> {
        match &self.file {
            Some(file) => Some(file.as_str()),
            None => self.config.as_ref()?.name(),
        }
    }
    /// Exactly one of `file`, `config` or `base`; `base` needs `config.vm.name` and is the
    /// only form that takes `append`. `number` is the 1-based entry position.
    pub fn ensure_shape(&self, number: usize) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            self.base.is_none() || self.file.is_none(),
            "VM entry {number}: base and file are exclusive"
        );
        firemage_errors::ensure_valid!(
            self.append.is_none() || self.base.is_some(),
            "VM entry {number}: append needs base"
        );
        if self.base.is_some() {
            firemage_errors::ensure_valid!(
                self.config.as_ref().and_then(VmConfig::name).is_some(),
                "VM entry {number}: base needs config.vm.name"
            );
        } else {
            firemage_errors::ensure_valid!(
                self.file.is_some() != self.config.is_some(),
                "VM entry {number} needs exactly one of file, config or base"
            );
        }
        Ok(())
    }
}
