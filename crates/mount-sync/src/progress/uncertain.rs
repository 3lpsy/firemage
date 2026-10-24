use crate::{Coordinator, Side};
use std::io;
impl Coordinator {
    /// Fresh scans resolve an absent ACK through current policy; never replay an uncertain write.
    pub(crate) fn resolve_uncertain(
        &mut self,
        id: &str,
        guest_identity: Option<&str>,
    ) -> io::Result<()> {
        let ids: Vec<_> = self.progress.owners.keys().cloned().collect();
        for owner_id in ids {
            let owner = &self.progress.owners[&owner_id];
            if owner.source_identity != self.journal.source_identity {
                continue;
            }
            let can_resolve_guest = owner_id == id
                && owner.guest_identity.as_deref() == guest_identity
                && owner.generation == self.generations_for(id);
            if !owner
                .uncertain_batch
                .iter()
                .any(|operation| operation.side != Side::Guest || can_resolve_guest)
            {
                continue;
            }
            let mut owner = owner.clone();
            let before = owner.uncertain_batch.len();
            owner
                .uncertain_batch
                .retain(|operation| operation.side == Side::Guest && !can_resolve_guest);
            if owner.uncertain_batch.len() != before {
                self.progress.put_owner(owner)?;
            }
        }
        Ok(())
    }
}
