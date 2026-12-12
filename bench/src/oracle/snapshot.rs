use crate::control::ensure_running;
use crate::error::Outcome;
use crate::jsonio::digest;
use base64::Engine;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const XATTR: &str = "user.firemage-bench";

/// Expected or observed tree state, keyed by the base64 of each raw relative path.
pub type Snapshot = BTreeMap<String, Value>;

/// What the oracle skips or adds: ignored prefixes, the skip size and file timestamps.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub ignored: Vec<Vec<u8>>,
    pub max_file_bytes: Option<u64>,
    pub file_timestamps: bool,
}

pub fn encode(value: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(value)
}

fn is_ignored(name: &[u8], ignored: &[Vec<u8>]) -> bool {
    ignored.iter().any(|prefix| {
        name == prefix.as_slice()
            || (name.starts_with(prefix) && name.get(prefix.len()) == Some(&b'/'))
    })
}

fn join(relative: &[u8], name: &[u8]) -> Vec<u8> {
    if relative.is_empty() {
        return name.to_vec();
    }
    [relative, b"/", name].concat()
}

/// An independent walk recording kind, mode, content hash, link target, xattr and hardlink groups.
pub fn snapshot(root: &Path, options: &Options) -> Outcome<Snapshot> {
    let mut records = Snapshot::new();
    let mut inodes: HashMap<(u64, u64), Vec<Vec<u8>>> = HashMap::new();
    let mut pending: Vec<Vec<u8>> = vec![Vec::new()];
    while let Some(relative) = pending.pop() {
        ensure_running()?;
        let directory: PathBuf = root.join(OsStr::from_bytes(&relative));
        let mut entries: Vec<_> = fs::read_dir(&directory)?.collect::<Result<_, _>>()?;
        entries.sort_by(|left, right| {
            left.file_name()
                .as_bytes()
                .cmp(right.file_name().as_bytes())
        });
        for entry in entries {
            let name = join(&relative, entry.file_name().as_bytes());
            if is_ignored(&name, &options.ignored) {
                continue;
            }
            let path = entry.path();
            let info = fs::symlink_metadata(&path)?;
            let kind = info.file_type();
            let mut record = Map::new();
            record.insert("mode".into(), json!(info.mode() & 0o7777));
            record.insert("xattrs".into(), json!({}));
            if kind.is_file() {
                if options
                    .max_file_bytes
                    .is_some_and(|maximum| info.len() > maximum)
                {
                    continue;
                }
                record.insert("kind".into(), json!("file"));
                record.insert("size".into(), json!(info.len()));
                record.insert("sha256".into(), json!(digest(&path)?));
                if options.file_timestamps {
                    record.insert(
                        "modified_ns".into(),
                        json!(info.mtime() * 1_000_000_000 + info.mtime_nsec()),
                    );
                }
                inodes
                    .entry((info.dev(), info.ino()))
                    .or_default()
                    .push(name.clone());
            } else if kind.is_dir() {
                record.insert("kind".into(), json!("directory"));
                pending.push(name.clone());
            } else if kind.is_symlink() {
                record.insert("kind".into(), json!("symlink"));
                record.insert(
                    "target".into(),
                    json!(encode(fs::read_link(&path)?.as_os_str().as_bytes())),
                );
            } else {
                continue;
            }
            if !kind.is_symlink()
                && let Some(value) = super::xattr::read(&path, XATTR)?
            {
                record.insert("xattrs".into(), json!({XATTR: encode(&value)}));
            }
            records.insert(encode(&name), Value::Object(record));
        }
    }
    for paths in inodes.values().filter(|paths| paths.len() > 1) {
        let Some(first) = paths.iter().min() else {
            continue;
        };
        let group = encode(first);
        for path in paths {
            if let Some(Value::Object(record)) = records.get_mut(&encode(path)) {
                record.insert("hardlink_group".into(), json!(group));
            }
        }
    }
    Ok(records)
}

/// Total payload bytes the expected tree's regular files hold.
pub fn payload_bytes(expected: &Snapshot) -> u64 {
    expected
        .values()
        .filter_map(|entry| entry.get("size").and_then(Value::as_u64))
        .sum()
}

pub fn to_value(snapshot: &Snapshot) -> Value {
    Value::Object(
        snapshot
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}
