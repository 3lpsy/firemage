use super::strict::Strict;
use crate::error::{Failure, Outcome};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

/// One newline-terminated JSON object, bounded, with duplicate keys and NaN refused.
pub fn json_line(data: &[u8], maximum: usize) -> Outcome<Map<String, Value>> {
    if data.len() > maximum || !data.ends_with(b"\n") {
        return Err(Failure::failed("oversized or incomplete probe JSON line"));
    }
    match serde_json::from_slice::<Strict>(data)?.0 {
        Value::Object(object) => Ok(object),
        _ => Err(Failure::failed("probe JSON must be an object")),
    }
}

/// Compact encoding with sorted keys, the form every report and manifest uses.
pub fn encoded(value: &Value) -> Vec<u8> {
    value.to_string().into_bytes()
}

/// Writes through a synced sibling then renames, refusing documents over `maximum` bytes.
pub fn atomic_json(path: &Path, value: &Value, maximum: usize) -> Outcome<()> {
    let data = encoded(value);
    if data.len() > maximum {
        return Err(Failure::failed(format!(
            "benchmark evidence exceeds the declared {} MiB report budget",
            maximum >> 20
        )));
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let mut output = fs::File::create(&temporary)?;
    output.write_all(&data)?;
    output.sync_all()?;
    fs::rename(&temporary, path)?;
    Ok(())
}

/// Reads at most `maximum` bytes of a regular file, refusing anything larger.
pub fn read_bounded(path: &Path, maximum: u64) -> Outcome<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(maximum + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > maximum {
        return Err(Failure::failed(format!(
            "{} exceeds {maximum} bytes",
            path.display()
        )));
    }
    Ok(data)
}

pub fn digest(path: &Path) -> Outcome<String> {
    let mut hasher = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hex::encode(hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
    }
}

pub fn digest_bytes(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}
