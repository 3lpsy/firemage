use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A relative path inside the directory it resolves against (the manifest's, or the
/// referencing file's): no `..`, no absolute, no NUL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);
impl RelPath {
    pub fn new(value: impl Into<String>) -> anyhow::Result<Self> {
        let value: String = value.into();
        let path = Path::new(&value);
        firemage_errors::ensure_valid!(
            !value.is_empty()
                && value.len() <= 4096
                && !value.contains('\0')
                && path.is_relative()
                && path
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
            "file paths must be relative, without traversal and inside their directory: {value:?}"
        );
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Canonical location under `base`; the file must exist and stay inside the directory.
    pub fn resolve(&self, base: &Path) -> anyhow::Result<PathBuf> {
        let base = std::fs::canonicalize(base)?;
        let path = std::fs::canonicalize(base.join(&self.0))
            .map_err(|error| firemage_errors::invalid!("{}: {error}", self.0))?;
        firemage_errors::ensure_valid!(
            path.starts_with(&base) && path.is_file(),
            "{} must be a regular file inside {}",
            self.0,
            base.display()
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
