use firemage_network_types::NetworkSetup;
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub(super) fn read(path: &Path) -> io::Result<NetworkSetup> {
    let bytes = read_bounded(path, 64 * 1024)?;
    let setup: NetworkSetup = serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    setup.ensure_valid().map_err(io::Error::other)?;
    Ok(setup)
}

pub(super) fn read_bounded(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(
            "network setup input must be a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::other("network setup input exceeds size limit"));
    }
    Ok(bytes)
}
