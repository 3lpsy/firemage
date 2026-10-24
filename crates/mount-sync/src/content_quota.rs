use crate::Coordinator;
use std::io;

impl Coordinator {
    /// A transaction can stage both endpoint trees. Completed transfers retain no content.
    pub(crate) fn ensure_object_space(&mut self, incoming: u64) -> io::Result<()> {
        let budget = self.limits.max_total_bytes.saturating_mul(2);
        let fits = || {
            let reserve = if self.packs.borrow().is_empty() {
                0
            } else {
                crate::pack::MAINTENANCE_RESERVE
            };
            self.object_bytes
                .get()
                .checked_add(incoming)
                .and_then(|n| n.checked_add(reserve))
                .is_some_and(|total| total <= budget)
        };
        if fits() {
            return Ok(());
        }
        self.flush_content()?;
        self.collect_objects()?;
        self.with_content_pins(|is_pinned| self.reclaim_content_space(incoming, budget, is_pinned))
    }

    fn reclaim_content_space(
        &self,
        incoming: u64,
        budget: u64,
        is_pinned: &dyn Fn(&firemage_mount_types::Digest) -> bool,
    ) -> io::Result<()> {
        loop {
            let reserve = if self.packs.borrow().is_empty() {
                0
            } else {
                crate::pack::MAINTENANCE_RESERVE
            };
            if self
                .object_bytes
                .get()
                .checked_add(incoming)
                .and_then(|n| n.checked_add(reserve))
                .is_some_and(|n| n <= budget)
            {
                return Ok(());
            }
            let Some(id) = self.packs.borrow().first_id() else {
                break;
            };
            // One reserved pack bounds the extra copies required to recover usable quota.
            if self
                .object_bytes
                .get()
                .checked_add(crate::pack::MAINTENANCE_RESERVE)
                .is_none_or(|n| n > budget)
            {
                break;
            }
            let result = self
                .packs
                .borrow_mut()
                .evacuate(id, is_pinned, self.operation.as_ref());
            self.verified.borrow_mut().clear();
            let change = match result {
                Ok(change) => change,
                Err(error) => {
                    self.object_bytes
                        .set(Self::measure_object_bytes(&self.root)?);
                    return Err(error);
                }
            };
            self.object_bytes.set(
                self.object_bytes
                    .get()
                    .checked_add(change.added)
                    .and_then(|bytes| bytes.checked_sub(change.removed))
                    .ok_or_else(|| io::Error::other("mount staging accounting is inconsistent"))?,
            );
        }
        Err(io::Error::other(
            "mount staging quota is occupied by unfinished transfers",
        ))
    }

    pub(crate) fn is_pack_space_available(&self, incoming: u64) -> bool {
        self.object_bytes
            .get()
            .checked_add(incoming)
            .and_then(|n| n.checked_add(crate::pack::MAINTENANCE_RESERVE))
            .is_some_and(|n| n <= self.limits.max_total_bytes.saturating_mul(2))
    }
}
