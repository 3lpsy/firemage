use crate::Config;
use anyhow::Context;
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub fn default_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into())).join(".config")
        })
        .join("firemage/config.toml")
}
pub fn read(path: &Path, explicit: bool) -> anyhow::Result<Config> {
    match std::fs::read_to_string(path) {
        Ok(text) => firemage_redact::from_toml(&text).context("invalid configuration TOML"),
        Err(e) if !explicit && e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}
pub fn lock_path(config: &Path) -> PathBuf {
    config.with_extension("lock")
}
/// Atomic private write: a uniquely named `<name>.*.tmp` next to the target, created 0600,
/// synced and renamed over `path`. A leftover from a crash can never block a later write.
pub fn write_private(path: &Path, content: &[u8]) -> anyhow::Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("private write path has no file name")?;
    let parent = match path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => {
            std::fs::create_dir_all(parent)?;
            parent
        }
        None => Path::new("."),
    };
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{name}."))
        .suffix(".tmp")
        .permissions(std::fs::Permissions::from_mode(0o600))
        .tempfile_in(parent)?;
    file.write_all(content)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}
