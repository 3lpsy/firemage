use std::path::{Path, PathBuf};

// An interrupted login must never pair a new session with the previous server's settings.
const MARKER: &[u8] = b"firemage-session-write-v1\n";

pub(crate) fn path(session: &Path) -> PathBuf {
    let mut path = session.as_os_str().to_owned();
    path.push(".pending");
    path.into()
}

pub(crate) fn ensure_clear(session: &Path) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(path(session)) {
        Ok(_) => anyhow::bail!(
            "a saved-session write was interrupted; run firemage login to repair it before using this session"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn begin(session: &Path) -> anyhow::Result<()> {
    let path = path(session);
    match std::fs::read(&path) {
        Ok(bytes) => anyhow::ensure!(
            bytes == MARKER,
            "the session pending path contains an unrelated file"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    firemage_config::write_private(&path, MARKER)
}

pub(crate) fn clear(session: &Path) -> anyhow::Result<()> {
    let path = path(session);
    match std::fs::read(&path) {
        Ok(bytes) => {
            anyhow::ensure!(
                bytes == MARKER,
                "the session pending path contains an unrelated file"
            );
            std::fs::remove_file(path)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
