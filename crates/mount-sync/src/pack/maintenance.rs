use super::format::{self, PackId};
use super::index::{PackStore, private_file};
use super::maintenance_record::{RECORD_MAX, RECORD_NAME, Record};
use super::reader::verify_file;
use firemage_mount_types::Digest;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;

pub(crate) const MAINTENANCE_RESERVE: u64 = format::MAX_PACK_BYTES + RECORD_MAX;

#[derive(Default)]
pub(crate) struct SpaceChange {
    pub added: u64,
    pub removed: u64,
}

impl PackStore {
    pub(crate) fn evacuate(
        &mut self,
        id: PackId,
        is_pinned: &dyn Fn(&Digest) -> bool,
        context: Option<&crate::OperationContext>,
    ) -> io::Result<SpaceChange> {
        let path = self.root.join(RECORD_NAME);
        if Record::read(&path)?.is_some() {
            return Err(format::invalid());
        }
        let pack = self.packs.get(&id).ok_or_else(format::invalid)?;
        let record = Record {
            id,
            checksum: pack.checksum,
            members: pack
                .members
                .iter()
                .filter(|member| is_pinned(&member.digest))
                .map(|member| (member.digest, member.size))
                .collect(),
        };
        self.maintenance = true;
        crate::storage::write_encoded(&path, &record.encode(), RECORD_MAX)?;
        self.resume_maintenance(is_pinned, context)?
            .ok_or_else(format::invalid)
    }

    pub(crate) fn resume_maintenance(
        &mut self,
        is_pinned: &dyn Fn(&Digest) -> bool,
        context: Option<&crate::OperationContext>,
    ) -> io::Result<Option<SpaceChange>> {
        let path = self.root.join(RECORD_NAME);
        let Some(record) = Record::read(&path)? else {
            self.maintenance = false;
            return Ok(None);
        };
        let mut change = SpaceChange::default();
        if let Some(pack) = self.packs.get(&record.id)
            && (pack.checksum != record.checksum
                || record.members.iter().any(|(digest, size)| {
                    !pack
                        .members
                        .iter()
                        .any(|m| m.digest == *digest && m.size == *size)
                })
                || pack.members.iter().any(|member| {
                    is_pinned(&member.digest)
                        && !record.members.iter().any(|(d, _)| d == &member.digest)
                }))
        {
            return Err(format::invalid());
        }
        for (digest, size) in &record.members {
            if !is_pinned(digest) {
                continue;
            }
            let destination = self.root.join(hex::encode(digest));
            match private_file(&destination) {
                Ok(mut file) => {
                    if file.metadata()?.len() != *size {
                        return Err(format::invalid());
                    }
                    verify_file(&mut file, 0, *size, *digest, context)?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let (file, _) = self.open_member(digest, *size)?;
                    self.copy_member(file, *digest, *size, context)?;
                    change.added = change
                        .added
                        .checked_add(*size)
                        .ok_or_else(format::invalid)?;
                }
                Err(error) => return Err(error),
            }
        }
        File::open(&self.root)?.sync_all()?;
        if self.packs.contains_key(&record.id) {
            match std::fs::remove_file(self.path(record.id, ".pack")) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            File::open(&self.root)?.sync_all()?;
            change.removed = self.remove_index(record.id)?.bytes;
        }
        std::fs::remove_file(path)?;
        File::open(&self.root)?.sync_all()?;
        self.maintenance = false;
        Ok(Some(change))
    }

    fn copy_member(
        &self,
        file: File,
        digest: Digest,
        size: u64,
        context: Option<&crate::OperationContext>,
    ) -> io::Result<()> {
        let temporary = self.root.join("_pack-member.next");
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        let result = (|| {
            let mut input = file.take(size);
            let mut writer = crate::verified_writer::VerifiedWriter::new(&mut output, size);
            let mut buffer = [0; 65536];
            loop {
                if let Some(context) = context {
                    context.checkpoint()?;
                }
                let count = input.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                std::io::Write::write_all(&mut writer, &buffer[..count])?;
                if let Some(context) = context {
                    context.record_recovery_verification(count as u64);
                }
            }
            writer.finish(digest)?;
            output.sync_all()?;
            std::fs::rename(&temporary, self.root.join(hex::encode(digest)))?;
            if let Some(context) = context {
                context.record_recovery_pack_evacuation(size);
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result
    }
}
