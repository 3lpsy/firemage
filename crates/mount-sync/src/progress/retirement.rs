use super::*;
use crate::{Coordinator, Endpoint};
use firemage_mount_types::EntryKind;
use std::io;
impl Coordinator {
    pub(crate) fn retire_progress(
        &mut self,
        id: &str,
        guest_identity: Option<&str>,
    ) -> io::Result<()> {
        let Some(owner) = self.progress.owners.get(id) else {
            return Ok(());
        };
        if owner.source_identity == self.journal.source_identity
            && owner.guest_identity.as_deref() == guest_identity
            && owner.generation == self.generations_for(id)
        {
            return Ok(());
        }
        self.retire_owner(id)
    }
    pub(crate) fn retire_owner(&mut self, id: &str) -> io::Result<()> {
        self.progress.remove_owner(id)
    }
    pub(crate) fn migrate_legacy_pending(
        &mut self,
        id: &str,
        guest: &mut dyn Endpoint,
    ) -> io::Result<()> {
        if self.progress.active.is_none()
            && let Some(pending) = self
                .journal
                .pending
                .as_ref()
                .filter(|pending| pending.progress_digest.is_none())
                .cloned()
        {
            // Older intent had no accepted-write log; fresh scans apply the existing baseline policy.
            let baseline = self.baselines.get(&pending.attachment)?;
            let mut pins = pending.pinned;
            for entry in pending.desired.values() {
                if let EntryKind::File { digest, .. } = entry.kind {
                    pins.insert(digest);
                }
            }
            let owner = OwnerProgress {
                attachment: pending.attachment.clone(),
                source_identity: self.journal.source_identity.clone(),
                guest_identity: baseline
                    .as_ref()
                    .and_then(|base| base.guest_identity.clone()),
                generation: baseline.as_ref().map_or(0, |base| base.binding_generation),
                marker: Marker {
                    digest: [0; 32],
                    sequence: 0,
                    revision: pending.revision,
                },
                source: Default::default(),
                guest: Default::default(),
                pins,
                uncertain: None,
                uncertain_batch: Vec::new(),
                legacy_guest: true,
            };
            self.progress.put_owner(owner)?;
            self.journal.revision = self.journal.revision.max(pending.revision);
            self.journal.pending = None;
            self.persist()?;
        }
        if let Some(mut owner) = self
            .progress
            .owners
            .get(id)
            .filter(|owner| owner.legacy_guest)
            .cloned()
        {
            if owner.guest_identity.is_some()
                && owner.guest_identity.as_deref() != guest.tree_identity()
                || owner.generation != self.generations_for(id)
            {
                return Ok(());
            }
            owner.legacy_guest = false;
            self.progress.put_owner(owner)?;
        }
        Ok(())
    }
}
