use super::index::PackStore;
use firemage_mount_types::Digest;
use std::{collections::BTreeSet, io};

impl PackStore {
    pub(crate) fn collect_candidates(
        &mut self,
        candidates: &BTreeSet<Digest>,
        is_pinned: &dyn Fn(&Digest) -> bool,
    ) -> io::Result<(u64, BTreeSet<Digest>)> {
        let packs: BTreeSet<_> = candidates
            .iter()
            .filter_map(|digest| self.locations.get(digest).map(|(id, _)| *id))
            .collect();
        let mut removed = 0u64;
        let mut digests = BTreeSet::new();
        for id in packs {
            let pack = &self.packs[&id];
            if pack.members.iter().any(|member| is_pinned(&member.digest)) {
                continue;
            }
            std::fs::remove_file(self.path(id, ".pack"))?;
            self.dirty = true;
            let pack = self.remove_index(id)?;
            removed = removed
                .checked_add(pack.bytes)
                .ok_or_else(super::format::invalid)?;
            digests.extend(pack.members.into_iter().map(|member| member.digest));
        }
        Ok((removed, digests))
    }
}
