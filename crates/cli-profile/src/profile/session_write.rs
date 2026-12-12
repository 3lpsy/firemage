use std::{
    fs::File,
    path::{Path, PathBuf},
};

pub(crate) struct SessionWrite {
    rollback: Option<(PathBuf, Option<Vec<u8>>)>,
    _lock: File,
}

impl SessionWrite {
    pub fn hold(lock: File) -> Self {
        Self {
            rollback: None,
            _lock: lock,
        }
    }

    pub fn replace(path: &Path, bytes: &[u8], lock: File) -> anyhow::Result<Self> {
        let previous = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        super::pending::begin(path)?;
        let mut guard = Self::hold(lock);
        guard.rollback = Some((path.to_owned(), previous));
        firemage_config::write_private(path, bytes)?;
        Ok(guard)
    }

    pub fn commit(mut self) -> anyhow::Result<()> {
        if let Some((path, _)) = self.rollback.take() {
            super::pending::clear(&path)?;
        }
        Ok(())
    }
}

impl Drop for SessionWrite {
    fn drop(&mut self) {
        if let Some((path, previous)) = &self.rollback {
            let result = match previous {
                Some(bytes) => firemage_config::write_private(path, bytes),
                None => std::fs::remove_file(path).map_err(Into::into),
            };
            if let Err(error) = result.and_then(|_| super::pending::clear(path)) {
                eprintln!(
                    "Could not restore the saved session after a configuration write failed: {error}"
                );
            }
        }
    }
}
