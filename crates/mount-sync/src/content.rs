use crate::Coordinator;
use firemage_mount_types::Digest;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;

impl Coordinator {
    pub(crate) fn has_content(&self, digest: Digest) -> io::Result<bool> {
        if self.packs.borrow().is_present(&digest) {
            return Ok(true);
        }
        match std::fs::symlink_metadata(self.root.join("objects").join(hex::encode(digest))) {
            Ok(metadata) if metadata.is_file() => Ok(true),
            Ok(_) => Err(io::Error::other("invalid mount recovery object")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn verify_content(&self, digest: Digest, size: u64) -> io::Result<()> {
        if self.verified.borrow().contains(&digest)
            && let Some(packed_size) = self.packs.borrow().member_size(&digest)
        {
            if packed_size != size {
                return Err(io::Error::other("mount recovery content size mismatch"));
            }
            return Ok(());
        }
        self.open_content(digest, size).map(|_| ())
    }

    pub(crate) fn open_content(&self, digest: Digest, size: u64) -> io::Result<Box<dyn Read>> {
        self.resume_content_maintenance()?;
        let (mut file, offset) = if self.packs.borrow().is_present(&digest) {
            self.packs.borrow().open_member(&digest, size)?
        } else {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(0x20000 | 0x800)
                .open(self.root.join("objects").join(hex::encode(digest)))?;
            if !file.metadata()?.is_file() || file.metadata()?.len() != size {
                return Err(io::Error::other("mount recovery content size mismatch"));
            }
            (file, 0)
        };
        if !self.verified.borrow().contains(&digest) {
            crate::pack::verify_file(&mut file, offset, size, digest, self.operation.as_ref())?;
            self.verified.borrow_mut().insert(digest);
        }
        file.seek(SeekFrom::Start(offset))?;
        Ok(Box::new(file.take(size)))
    }

    /// Content names become durable before either journal pins or execution intents.
    pub(crate) fn flush_content(&self) -> io::Result<()> {
        self.packs.borrow_mut().seal(self.operation.as_ref())?;
        if self.objects_dirty.get() || self.packs.borrow().is_dirty() {
            File::open(self.root.join("objects"))?.sync_all()?;
            #[cfg(feature = "benchmark-faults")]
            crate::benchmark::checkpoint("staged-object-durable", None);
            self.objects_dirty.set(false);
            self.packs.borrow_mut().clear_dirty();
            if let Some(context) = &self.operation {
                context.record_object_barrier();
            }
        }
        if let Some(context) = &self.operation {
            context.set_recovery_store_bytes(self.object_bytes.get());
        }
        Ok(())
    }

    pub(crate) fn add_content_bytes(&self, bytes: u64) -> io::Result<()> {
        self.object_bytes.set(
            self.object_bytes
                .get()
                .checked_add(bytes)
                .ok_or_else(|| io::Error::other("mount staging size overflow"))?,
        );
        Ok(())
    }
}
