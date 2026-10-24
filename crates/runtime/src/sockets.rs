use std::path::{Path, PathBuf};

/// `sun_path` holds 108 bytes including the terminator.
pub(crate) const UNIX_PATH_MAX: usize = 108;
/// `sockets/` plus a 12-hex name and `.sock`: the longest name this crate creates.
const SOCKET_NAME_BUDGET: usize = "/sockets/".len() + 12 + ".sock".len();

/// A fresh managed socket path under `data_dir`, kept short so deep data directories still fit.
pub fn socket_path(data_dir: &Path) -> PathBuf {
    let id = uuid::Uuid::new_v4().simple().to_string();
    data_dir.join("sockets").join(format!("{}.sock", &id[..12]))
}

/// Fails when a managed socket under `data_dir` could not be bound on Linux.
pub fn ensure_socket_path_fits(data_dir: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        data_dir.as_os_str().len() + SOCKET_NAME_BUDGET < UNIX_PATH_MAX,
        "data directory {} is too deep for Unix socket paths (at most {} bytes)",
        data_dir.display(),
        UNIX_PATH_MAX - SOCKET_NAME_BUDGET - 1
    );
    Ok(())
}

#[cfg(test)]
#[path = "tests/sockets_tests.rs"]
mod tests;
