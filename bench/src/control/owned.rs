use crate::error::{Failure, Outcome};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const MARKER: &str = ".firemage-benchmark";
const MARKER_TEXT: &str = "firemage-mount-bench-v1\n";

/// A 0700 case root that cleanup recognizes by its ownership marker.
pub fn owned_root(parent: &Path, name: &str) -> Outcome<PathBuf> {
    let root = parent.join(name);
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    fs::write(root.join(MARKER), MARKER_TEXT)?;
    Ok(root)
}

/// A fresh 0711 directory under `parent`, named with a random suffix like `mkdtemp`.
pub fn scratch_dir(parent: &Path, prefix: &str) -> Outcome<PathBuf> {
    for _ in 0..16 {
        let path = parent.join(format!(
            "{prefix}{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o711))?;
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(Failure::failed(
        "cannot allocate a unique scratch directory",
    ))
}

/// Removes an immediate child of `parent` only when it carries the marker and holds no mount.
pub fn remove_owned(root: &Path, parent: &Path) -> Outcome<()> {
    let parent = fs::canonicalize(parent)?;
    let metadata = fs::symlink_metadata(root)?;
    let resolved_parent = root.parent().map(fs::canonicalize).transpose()?;
    if metadata.file_type().is_symlink()
        || resolved_parent.as_deref() != Some(parent.as_path())
        || root == parent
    {
        return Err(Failure::failed(
            "refusing cleanup outside the immediate owned parent",
        ));
    }
    let marker = root.join(MARKER);
    let is_marked = fs::symlink_metadata(&marker).is_ok_and(|meta| meta.is_file())
        && fs::read_to_string(&marker).is_ok_and(|text| text == MARKER_TEXT);
    if !is_marked {
        return Err(Failure::failed(
            "refusing cleanup without benchmark ownership marker",
        ));
    }
    if holds_mount(root)? {
        return Err(Failure::failed("owned mount remains; preserving scratch"));
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

fn holds_mount(root: &Path) -> Outcome<bool> {
    let text = fs::read_to_string("/proc/self/mountinfo")?;
    let root = root.to_string_lossy();
    let prefix = format!("{root}/");
    Ok(text
        .lines()
        .filter_map(|line| line.split_whitespace().nth(4))
        .any(|point| point == root || point.starts_with(&prefix)))
}
