use super::format::{self, Member, Pack, PackId};
use super::index::PackStore;
use firemage_mount_types::Digest;
use sha2::{Digest as _, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct Pending {
    pub id: PackId,
    pub file: File,
    pub members: Vec<Member>,
    pub payload: u64,
}

impl PackStore {
    pub(crate) fn capture_cost(&self, size: u64) -> u64 {
        size + format::INDEX_ENTRY
            + if self.pending.as_ref().is_some_and(|p| {
                p.members.len() < format::MAX_MEMBERS && p.payload + size <= format::MAX_PAYLOAD
            }) {
                0
            } else {
                format::HEADER + format::FOOTER
            }
    }

    pub(crate) fn capture(
        &mut self,
        digest: Digest,
        size: u64,
        context: Option<&crate::OperationContext>,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        if !self.is_admissible(size) || self.is_present(&digest) {
            return Err(format::invalid());
        }
        if self.pending.as_ref().is_some_and(|p| {
            p.members.len() == format::MAX_MEMBERS || p.payload + size > format::MAX_PAYLOAD
        }) {
            self.seal(context)?;
        }
        if self.pending.is_none() {
            self.create()?;
        }
        let pending = self.pending.as_mut().ok_or_else(format::invalid)?;
        let offset = format::HEADER + pending.payload;
        if let Err(error) = write(&mut pending.file) {
            if let Err(rollback) = pending
                .file
                .set_len(offset)
                .and_then(|_| pending.file.seek(SeekFrom::Start(offset)).map(|_| ()))
            {
                self.poisoned = true;
                return Err(rollback);
            }
            if pending.members.is_empty() {
                let id = pending.id;
                self.pending = None;
                std::fs::remove_file(self.path(id, ".next"))?;
                self.dirty = true;
            }
            return Err(error);
        }
        if pending.file.stream_position()? != offset + size {
            self.poisoned = true;
            return Err(format::invalid());
        }
        pending.members.push(Member {
            digest,
            offset,
            size,
        });
        pending.payload += size;
        Ok(())
    }

    pub(crate) fn seal(&mut self, context: Option<&crate::OperationContext>) -> io::Result<()> {
        if self.poisoned {
            return Err(format::invalid());
        }
        let Some(pending) = self.pending.as_mut() else {
            return Ok(());
        };
        pending.members.sort_unstable_by_key(|member| member.digest);
        let trailer = format::trailer(pending.id, &pending.members, pending.payload);
        let payload_end = format::HEADER + pending.payload;
        pending.file.seek(SeekFrom::Start(payload_end))?;
        pending.file.write_all(&trailer)?;
        pending.file.set_len(payload_end + trailer.len() as u64)?;
        pending.file.sync_all()?;
        if let Some(context) = context {
            context.record_recovery_pack_flush();
        }
        let pack = Pack {
            members: pending.members.clone(),
            bytes: payload_end + trailer.len() as u64,
            checksum: *trailer.last_chunk().ok_or_else(format::invalid)?,
        };
        let id = pending.id;
        std::fs::rename(self.path(id, ".next"), self.path(id, ".pack"))?;
        self.dirty = true;
        self.pending = None;
        let count = pack.members.len();
        self.insert(id, pack)?;
        if let Some(context) = context {
            context.record_recovery_pack(count);
        }
        Ok(())
    }

    fn create(&mut self) -> io::Result<()> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        for _ in 0..16 {
            let mut hash = Sha256::new();
            hash.update(std::process::id().to_le_bytes());
            hash.update(SEQUENCE.fetch_add(1, Ordering::Relaxed).to_le_bytes());
            hash.update(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(io::Error::other)?
                    .as_nanos()
                    .to_le_bytes(),
            );
            let id: PackId = *hash
                .finalize()
                .as_slice()
                .first_chunk()
                .ok_or_else(format::invalid)?;
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(self.path(id, ".next"))
            {
                Ok(mut file) => {
                    file.write_all(&format::header(id))?;
                    self.pending = Some(Pending {
                        id,
                        file,
                        members: Vec::new(),
                        payload: 0,
                    });
                    return Ok(());
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("mount recovery pack name collision"))
    }
}
