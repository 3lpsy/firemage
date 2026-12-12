use crate::Entry;
use crate::read::{DOCUMENT_MAX_BYTES, parse_unquoted, read_text};
use firemage_errors::ExpectedContext;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A Secret supplied by env, file, a remote source, or an existing catalog entry.
/// Relative value files resolve beside the declaring file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<firemage_wire::VaultKvSource>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
}

/// A secrets declaration file: `secrets = [...]`, the manifest section's own shape.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretsFile {
    #[serde(default)]
    secrets: Vec<Entry<SecretEntry>>,
}
impl SecretsFile {
    fn declarations(self) -> anyhow::Result<Vec<SecretEntry>> {
        self.secrets
            .into_iter()
            .map(|entry| match entry {
                Entry::Inline(secret) => Ok(secret),
                Entry::File { .. } => Err(firemage_errors::invalid!(
                    "secrets files hold declarations, not file references (a value file also needs name)"
                )),
            })
            .collect()
    }
}

/// A secrets file's declarations as written, without interpolation (`manifest add --inline`).
pub fn read_secrets_file(path: &Path) -> anyhow::Result<Vec<SecretEntry>> {
    let label = path.display().to_string();
    let text = read_text(path, DOCUMENT_MAX_BYTES).context_invalid(label.clone())?;
    parse_unquoted::<SecretsFile>(&text, &label)?.declarations()
}

/// A referenced declaration file, interpolated. It must parse before `${VAR}` is read and no
/// error quotes it, so a value file named here by mistake never reaches the terminal.
fn read_declarations(path: &Path, label: &str) -> anyhow::Result<Vec<SecretEntry>> {
    let text = read_text(path, DOCUMENT_MAX_BYTES).context_invalid(label.to_owned())?;
    parse_unquoted::<toml::Table>(&text, label)?;
    let text = crate::interpolate_toml(&text).context_invalid(label.to_owned())?;
    parse_unquoted::<SecretsFile>(&text, label)?
        .declarations()
        .context_invalid(label.to_owned())
}

/// Every declaration in order with file entries expanded; relative value files become
/// absolute against the directory of the file naming them.
pub(crate) fn resolve(
    base: &Path,
    entries: &[Entry<SecretEntry>],
) -> anyhow::Result<Vec<SecretEntry>> {
    let mut secrets = Vec::new();
    for entry in entries {
        match entry {
            Entry::Inline(secret) => secrets.push(secret.clone().rebased(base)),
            Entry::File { file } => {
                let path = file.resolve(base)?;
                let dir = path
                    .parent()
                    .context_invalid("secrets file has no directory")?;
                let declared = read_declarations(&path, file.as_str())?;
                secrets.extend(declared.into_iter().map(|secret| secret.rebased(dir)));
            }
        }
    }
    Ok(secrets)
}

impl SecretEntry {
    fn rebased(mut self, dir: &Path) -> Self {
        if let Some(file) = &mut self.file
            && file.is_relative()
        {
            *file = dir.join(&*file);
        }
        self
    }
    /// One value source at most, a valid variable name and a plausible path.
    pub(crate) fn ensure_valid(&self) -> anyhow::Result<()> {
        if let Some(source) = &self.source {
            firemage_errors::ensure_valid!(
                self.env.is_none() && self.file.is_none(),
                "remote Secret sources cannot have a local env or file value"
            );
            source
                .ensure_valid()
                .map_err(|error| firemage_errors::invalid!("{error}"))?;
        }
        firemage_errors::ensure_valid!(
            self.env.is_none() || self.file.is_none(),
            "secret {}: env and file are exclusive",
            self.name
        );
        if let Some(env) = &self.env {
            crate::ensure_env_name(env)?;
        }
        if let Some(file) = &self.file {
            let bytes = file.as_os_str().as_encoded_bytes();
            firemage_errors::ensure_valid!(
                !bytes.is_empty() && bytes.len() <= 4096 && !bytes.contains(&0),
                "secret {}: invalid file path",
                self.name
            );
        }
        Ok(())
    }
    /// An unset variable or a missing or irregular value file, reported offline as a warning.
    pub(crate) fn warning(&self) -> Option<String> {
        match (&self.env, &self.file) {
            (Some(env), _) if std::env::var_os(env).is_none() => Some(format!(
                "secret {} reads unset environment variable {env}",
                self.name
            )),
            (None, Some(file)) if !file.is_file() => Some(format!(
                "secret {} reads {}, which is missing or not a regular file",
                self.name,
                file.display()
            )),
            _ => None,
        }
    }
    /// The value to upload, from `env` or `file` (exact bytes, final newline kept); `None`
    /// when the secret must already exist. Errors name the source, never the value.
    pub fn value(&self) -> anyhow::Result<Option<String>> {
        self.ensure_valid()?;
        let value = match (&self.env, &self.file) {
            (Some(env), _) => std::env::var(env).context_invalid({
                format!("secret {} needs environment variable {env}", self.name)
            })?,
            (None, Some(file)) => read_text(file, firemage_wire::SECRET_VALUE_MAX_BYTES as u64)
                .context_invalid(format!("secret {} reads {}", self.name, file.display()))?,
            (None, None) => return Ok(None),
        };
        firemage_wire::ensure_secret_value(&value)
            .context_invalid(format!("secret {}", self.name))?;
        Ok(Some(value))
    }
}
