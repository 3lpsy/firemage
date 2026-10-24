use firemage_mount_types::Limits;
use serde::{Serialize, de::DeserializeOwned};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

// Generous per-entry JSON budget; realistic entries serialize to about 350 bytes.
const ENTRY_BYTES: u64 = 1024;
const SLACK: u64 = 1024 * 1024;

/// Cap for one baseline file: its source and guest manifests.
pub(crate) fn baseline_cap(limits: &Limits) -> u64 {
    (limits.max_entries as u64).saturating_mul(2 * ENTRY_BYTES) + SLACK
}

/// Keep the legacy journal read cap so upgrades accept existing state.
pub(crate) fn journal_cap(limits: &Limits) -> u64 {
    (limits.max_entries as u64).saturating_mul(5 * ENTRY_BYTES) + SLACK
}

/// Streams a private JSON file; a missing file is `None`.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path, max_bytes: u64) -> io::Result<Option<T>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc_no_follow())
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !file.metadata()?.is_file() || file.metadata()?.len() > max_bytes {
        return Err(io::Error::other("mount journal exceeds limit"));
    }
    serde_json::from_reader(BufReader::new(file.take(max_bytes)))
        .map(Some)
        .map_err(io::Error::other)
}

/// Replaces `path` atomically with a bounded JSON encoding of `value`.
pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T, max_bytes: u64) -> io::Result<()> {
    write_atomic(path, max_bytes, |writer| {
        serde_json::to_writer(writer, value).map_err(|error| {
            error
                .io_error_kind()
                .map_or_else(|| io::Error::other(error.to_string()), io::Error::from)
        })
    })
}

pub(crate) fn write_encoded(path: &Path, bytes: &[u8], max_bytes: u64) -> io::Result<()> {
    write_atomic(path, max_bytes, |writer| writer.write_all(bytes))
}

fn write_atomic(
    path: &Path,
    max_bytes: u64,
    encode: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let temp = path.with_extension("next");
    let _ = std::fs::remove_file(&temp);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| {
        let mut writer = BufWriter::new(Bounded {
            inner: &file,
            remaining: max_bytes,
        });
        encode(&mut writer)?;
        writer.flush()?;
        drop(writer);
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
        if result
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::FileTooLarge)
        {
            return Err(io::Error::other("mount journal exceeds limit"));
        }
        return result;
    }
    File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()
}

struct Bounded<'a> {
    inner: &'a File,
    remaining: u64,
}
impl Write for Bounded<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(io::Error::from(io::ErrorKind::FileTooLarge));
        }
        let written = self.inner.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(target_os = "linux")]
fn libc_no_follow() -> i32 {
    0x20000
}
#[cfg(not(target_os = "linux"))]
fn libc_no_follow() -> i32 {
    0
}
