use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Logical and allocated bytes of distinct regular inodes, so sparse holes and hardlinks show.
pub fn storage_bytes(root: &Path) -> Value {
    let (mut logical, mut allocated) = (0u64, 0u64);
    let mut inodes = HashSet::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(info) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if info.is_dir() {
                pending.push(entry.path());
            } else if info.is_file() && inodes.insert((info.dev(), info.ino())) {
                logical += info.len();
                allocated += info.blocks() * 512;
            }
        }
    }
    json!({"logical_bytes": logical, "allocated_bytes": allocated})
}
