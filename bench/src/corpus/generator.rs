#![allow(unsafe_code)]
use crate::error::Outcome;
use sha2::{Digest, Sha256};
use sha3::Shake256;
use sha3::digest::{ExtendableOutput, Update, XofReader};
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const GENERATOR: &str = "shake256-block-v1";
pub const SEED: &[u8] = b"firemage-sync-benchmark-2026-10-06-v1";
pub const BLOCK: usize = 64 * 1024;
pub const STAMP_NS: i64 = 1_730_000_000_123_456_789;

/// Block `number` of file `index`: SHAKE256 over the seed and both big-endian u64s.
pub fn block(index: u64, number: u64) -> Vec<u8> {
    let mut hasher = Shake256::default();
    hasher.update(SEED);
    hasher.update(&index.to_be_bytes());
    hasher.update(&number.to_be_bytes());
    let mut output = vec![0; BLOCK];
    hasher.finalize_xof().read(&mut output);
    output
}

/// Sets both timestamps of a path (following links) to `stamp` nanoseconds since the epoch.
pub fn set_times(path: &Path, stamp: i64) -> Outcome<()> {
    let name =
        std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    let time = libc::timespec {
        tv_sec: stamp.div_euclid(1_000_000_000),
        tv_nsec: stamp.rem_euclid(1_000_000_000),
    };
    // SAFETY: a valid C path and two timespecs that outlive the call.
    if unsafe { libc::utimensat(libc::AT_FDCWD, name.as_ptr(), [time, time].as_ptr(), 0) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

fn ensure_parents(path: &Path) -> Outcome<()> {
    let mut created: Vec<PathBuf> = Vec::new();
    let mut parent = path.parent();
    while let Some(directory) =
        parent.filter(|directory| !directory.as_os_str().is_empty() && !directory.exists())
    {
        created.push(directory.to_path_buf());
        parent = directory.parent();
    }
    for directory in created.iter().rev() {
        fs::create_dir(directory)?;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Writes a deterministic 0644 file stamped at `STAMP_NS` and returns its SHA-256.
pub fn write_file(path: &Path, size: u64, index: u64, duplicate: bool) -> Outcome<String> {
    ensure_parents(path)?;
    let mut hasher = Sha256::new();
    let mut target = fs::File::create(path)?;
    let mut offset = 0;
    let mut number = 0;
    while offset < size {
        let length = (size - offset).min(BLOCK as u64) as usize;
        let data = block(if duplicate { 0 } else { index }, number);
        target.write_all(&data[..length])?;
        Digest::update(&mut hasher, &data[..length]);
        offset += length as u64;
        number += 1;
    }
    drop(target);
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    set_times(path, STAMP_NS)?;
    Ok(hex::encode(hasher.finalize()))
}

/// `write_file` for a raw byte path, used by the non-UTF-8 name corpus.
pub fn write_raw(path: &[u8], size: u64, index: u64) -> Outcome<String> {
    write_file(Path::new(OsStr::from_bytes(path)), size, index, false)
}
