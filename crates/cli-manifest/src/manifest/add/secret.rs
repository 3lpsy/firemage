//! `manifest add secret`: one declaration, or a secrets declaration file.
use firemage_manifest::{Entry, Manifest, SecretEntry};
use std::path::{Path, PathBuf};

pub(super) fn add(
    manifest: &mut Manifest,
    base: &Path,
    name: String,
    env: Option<String>,
    value_file: Option<String>,
) -> anyhow::Result<()> {
    manifest.add_secret(Entry::Inline(SecretEntry {
        source: None,
        name,
        env,
        file: value_file.map(|path| value_path(base, path)).transpose()?,
    }))
}

/// A reference to FILE, or with `inline` its declarations copied as written. Relative value
/// files are relative to FILE, so a copy keeps them only from the manifest's own directory.
pub(super) fn add_file(
    manifest: &mut Manifest,
    base: &Path,
    path: &Path,
    inline: bool,
) -> anyhow::Result<()> {
    if !inline {
        return manifest.add_secret(Entry::File {
            file: super::relative(base, path)?,
        });
    }
    let declarations = firemage_manifest::read_secrets_file(path)?;
    let is_same_dir =
        std::fs::canonicalize(path)?.parent() == Some(std::fs::canonicalize(base)?.as_path());
    for secret in declarations {
        anyhow::ensure!(
            is_same_dir || secret.file.as_ref().is_none_or(|file| file.is_absolute()),
            "secret {}: its file is relative to {}; reference that file instead of --inline",
            secret.name,
            path.display()
        );
        manifest.add_secret(Entry::Inline(secret))?;
    }
    Ok(())
}

/// `--value-file` as stored: kept as written when absolute or a `${VAR}` template; otherwise
/// taken from the working directory and stored relative to the manifest when inside it.
fn value_path(base: &Path, path: String) -> anyhow::Result<PathBuf> {
    if path.starts_with('$') || Path::new(&path).is_absolute() {
        return Ok(path.into());
    }
    let full = std::path::absolute(&path)?;
    Ok(match full.strip_prefix(std::path::absolute(base)?) {
        Ok(relative) => relative.to_path_buf(),
        Err(_) => full,
    })
}
