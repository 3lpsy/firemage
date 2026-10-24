use crate::{
    staging::{Staging, is_descriptor_pressure},
    sys,
};
use firemage_mount_sync::{OperationContext, changed};
use sha2::{Digest, Sha256};
use std::{
    ffi::CString,
    fs::File,
    io,
    os::{fd::AsRawFd, unix::fs::FileExt},
};

pub(crate) struct PreparedFile {
    pub(super) file: File,
    pub(super) slot: CString,
    pub(super) version: Option<(libc::stat, [u8; 32])>,
}
impl PreparedFile {
    pub(crate) fn ensure_current(
        &self,
        stage: &Staging,
        context: Option<&OperationContext>,
    ) -> io::Result<()> {
        let (expected, digest) = self
            .version
            .as_ref()
            .ok_or_else(|| io::Error::other("mount batch file was not prepared"))?;
        self.ensure_version(stage, expected)?;
        // Same-inode overwrites can retain both timestamps, even with nanosecond fields.
        let mut hash = Sha256::new();
        let mut offset = 0u64;
        let mut buffer = [0u8; 65536];
        while offset < expected.st_size as u64 {
            if let Some(context) = context {
                context.checkpoint()?;
            }
            let remaining = (expected.st_size as u64 - offset).min(buffer.len() as u64) as usize;
            let count = match self.file.read_at(&mut buffer[..remaining], offset) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            if count == 0 {
                return Err(changed("mount prepared file shortened"));
            }
            hash.update(&buffer[..count]);
            offset += count as u64;
        }
        let actual: [u8; 32] = hash.finalize().into();
        if &actual != digest {
            return Err(changed("mount prepared content changed"));
        }
        self.ensure_version(stage, expected)
    }

    fn ensure_version(&self, stage: &Staging, expected: &libc::stat) -> io::Result<()> {
        if !sys::same(expected, &sys::stat(self.file.as_raw_fd())?)
            || !sys::same(
                expected,
                &sys::stat_at_cstr(stage.directory.as_raw_fd(), &self.slot)?,
            )
        {
            return Err(changed("mount prepared file changed"));
        }
        Ok(())
    }
}

pub(super) struct PreparedBatch {
    pub(super) stage: Staging,
    pub(super) files: Vec<PreparedFile>,
}
impl PreparedBatch {
    pub(super) fn reserve(parent: i32, count: usize) -> io::Result<Option<Self>> {
        let Some(stage) = Staging::reserve_batch(parent, count)? else {
            return Ok(None);
        };
        let mut batch = Self {
            stage,
            files: Vec::with_capacity(count),
        };
        let allocation = (|| {
            for index in 0..count {
                let slot = batch.stage.slot(index);
                let file = batch.stage.open_file(&slot)?;
                batch.files.push(PreparedFile {
                    file,
                    slot,
                    version: None,
                });
            }
            let mut headroom = Vec::with_capacity(4);
            for _ in 0..4 {
                headroom.push(sys::duplicate(batch.stage.directory.as_raw_fd())?);
            }
            Ok(())
        })();
        match allocation {
            Ok(()) => Ok(Some(batch)),
            Err(error) if is_descriptor_pressure(&error) => {
                batch.cleanup()?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
    pub(super) fn cleanup(&mut self) -> io::Result<()> {
        let mut owned = Vec::new();
        for file in &self.files {
            match sys::stat_at_cstr(self.stage.directory.as_raw_fd(), &file.slot) {
                Ok(current) => {
                    let held = sys::stat(file.file.as_raw_fd())?;
                    if (current.st_dev, current.st_ino) != (held.st_dev, held.st_ino)
                        || current.st_mode & libc::S_IFMT != libc::S_IFREG
                        || current.st_nlink != 1
                    {
                        return Err(changed("mount scratch slot ownership changed"));
                    }
                    owned.push((file.slot.clone(), current));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error),
            }
        }
        for (slot, expected) in owned {
            if !sys::same(
                &expected,
                &sys::stat_at_cstr(self.stage.directory.as_raw_fd(), &slot)?,
            ) {
                return Err(changed("mount scratch slot changed during cleanup"));
            }
            sys::cvt(unsafe {
                libc::unlinkat(self.stage.directory.as_raw_fd(), slot.as_ptr(), 0)
            })?;
        }
        self.files.clear();
        self.stage.remove_empty()
    }
}
impl Drop for PreparedBatch {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

#[cfg(test)]
#[path = "../tests/prepared_content_tests.rs"]
mod tests;
