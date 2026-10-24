use super::Views;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

pub(super) const DIRECTORY: &str = "/run/firemage-mounts/roots";
const RECORD: &str = "/run/firemage-mounts/roots/views.json";

pub(super) fn ensure_directory() -> io::Result<File> {
    crate::control::directory(DIRECTORY, true)
}

pub(super) fn is_backing_path(path: &str) -> bool {
    is_backing_path_in(path, std::path::Path::new(DIRECTORY))
}

fn is_backing_path_in(path: &str, directory: &std::path::Path) -> bool {
    path.strip_prefix(&format!("{}/", directory.display()))
        .is_some_and(|name| uuid::Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name))
}

pub(super) fn retire(views: &Views) -> io::Result<()> {
    ensure_directory()?;
    retire_in(views, std::path::Path::new(DIRECTORY))
}

fn retire_in(views: &Views, directory: &std::path::Path) -> io::Result<()> {
    if views
        .roots
        .values()
        .any(|view| !is_backing_path_in(&view.backing, directory))
    {
        return Err(super::invalid());
    }
    for view in views.roots.values() {
        // rmdir refuses live mounts and nonempty directories; old mount IDs are never used.
        match std::fs::remove_dir(&view.backing) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    std::fs::remove_file(directory.join("views.json"))?;
    File::open(directory)?.sync_all()
}

#[cfg(test)]
#[path = "../tests/read_only_storage_tests.rs"]
mod tests;

pub(super) fn load() -> io::Result<Option<Views>> {
    match std::fs::symlink_metadata(DIRECTORY) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(_) => {
            ensure_directory()?;
        }
    }
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(RECORD)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.uid() != 0
        || metadata.mode() & 0o077 != 0
        || metadata.nlink() != 1
    {
        return Err(super::invalid());
    }
    let mut bytes = Vec::new();
    file.take(256 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 256 * 1024 {
        return Err(super::invalid());
    }
    let views: Views = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if views.roots.len() > 64 {
        return Err(super::invalid());
    }
    Ok(Some(views))
}

pub(super) fn save(views: &Views) -> io::Result<()> {
    let directory = ensure_directory()?;
    let temporary = format!("{DIRECTORY}/.views-{}", uuid::Uuid::new_v4());
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&temporary)?;
        file.write_all(&serde_json::to_vec(views).map_err(io::Error::other)?)?;
        file.sync_all()?;
        std::fs::rename(&temporary, RECORD)?;
        directory.sync_all()
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}
