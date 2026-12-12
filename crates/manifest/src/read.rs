use crate::RelPath;
use firemage_errors::ExpectedContext;
use serde::de::DeserializeOwned;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Referenced TOML documents and userdata scripts.
pub(crate) const DOCUMENT_MAX_BYTES: u64 = 1024 * 1024;

/// A regular file of at most `max` bytes; the size is checked before reading.
pub(crate) fn read_bounded(path: &Path, max: u64) -> anyhow::Result<Vec<u8>> {
    // Devices are never opened; a FIFO swapped in after this check opens without blocking.
    firemage_errors::ensure_valid!(std::fs::metadata(path)?.is_file(), "not a regular file");
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    firemage_errors::ensure_valid!(meta.is_file(), "not a regular file");
    firemage_errors::ensure_valid!(meta.len() <= max, "larger than {max} bytes");
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(max + 1).read_to_end(&mut bytes)?;
    firemage_errors::ensure_valid!(bytes.len() as u64 <= max, "larger than {max} bytes");
    Ok(bytes)
}

/// `read_bounded` as UTF-8 text.
pub(crate) fn read_text(path: &Path, max: u64) -> anyhow::Result<String> {
    String::from_utf8(read_bounded(path, max)?)
        .map_err(|_| firemage_errors::invalid!("not UTF-8 text"))
}

/// A TOML document read, `${VAR}`-interpolated like the manifest, then parsed; errors name
/// `label`.
pub(crate) fn parse_toml_file<T: DeserializeOwned>(path: &Path, label: &str) -> anyhow::Result<T> {
    let text = read_text(path, DOCUMENT_MAX_BYTES).context_invalid(label.to_owned())?;
    let text = crate::interpolate_toml(&text).context_invalid(label.to_owned())?;
    firemage_redact::from_toml(&text).context_invalid(format!("invalid TOML in {label}"))
}

/// A referenced document under the manifest directory.
pub(crate) fn read_toml<T: DeserializeOwned>(base: &Path, file: &RelPath) -> anyhow::Result<T> {
    parse_toml_file(&file.resolve(base)?, file.as_str())
}

/// `toml::from_str` whose error gives the position and message but never quotes the source,
/// for documents that may be a secret value named by mistake.
pub(crate) fn parse_unquoted<T: DeserializeOwned>(text: &str, label: &str) -> anyhow::Result<T> {
    firemage_redact::from_toml(text)
        .map_err(|error| firemage_errors::invalid!("invalid TOML in {label} at {error}"))
}
