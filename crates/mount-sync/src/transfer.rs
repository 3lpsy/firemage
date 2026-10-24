use crate::{Coordinator, Endpoint};
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;

impl Coordinator {
    pub(crate) fn capture(
        &mut self,
        endpoint: &mut dyn Endpoint,
        path: &RelativePath,
        entry: &Entry,
    ) -> io::Result<()> {
        if let Some(context) = &self.operation {
            context.observe_entry("capture", path, entry)?;
        }
        let EntryKind::File { size, digest } = entry.kind else {
            return Ok(());
        };
        self.resume_content_maintenance()?;
        if self.has_content(digest)? {
            return self.verify_content(digest, size);
        }
        let cost = self.packs.borrow().capture_cost(size);
        if self.packs.borrow().is_admissible(size) && self.is_pack_space_available(cost) {
            let is_transport = !endpoint.is_local();
            self.packs
                .borrow_mut()
                .capture(digest, size, self.operation.as_ref(), |file| {
                    let mut verified = crate::verified_writer::VerifiedWriter::new(file, size);
                    endpoint.read(
                        path,
                        entry,
                        &mut self.rate.writer(&mut verified).with_throttle(is_transport),
                    )?;
                    verified.finish(digest)
                })?;
            self.add_content_bytes(cost)?;
            self.verified.borrow_mut().insert(digest);
            return Ok(());
        }
        self.ensure_object_space(size)?;
        let target = self.root.join("objects").join(hex::encode(digest));
        let temp = self.root.join("transfer.next");
        let _ = std::fs::remove_file(&temp);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        let result = (|| {
            let mut sparse = crate::SparseWriter::new(&mut file, size);
            let mut verified = crate::verified_writer::VerifiedWriter::new(&mut sparse, size);
            let is_transport = !endpoint.is_local();
            endpoint.read(
                path,
                entry,
                &mut self.rate.writer(&mut verified).with_throttle(is_transport),
            )?;
            verified.finish(digest)?;
            sparse.finish()?;
            file.sync_all()?;
            std::fs::rename(&temp, &target)?;
            self.objects_dirty.set(true);
            self.add_content_bytes(size)?;
            // The stage barrier publishes all object names before pins or endpoint mutations.
            self.verified.borrow_mut().insert(digest);
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
}
