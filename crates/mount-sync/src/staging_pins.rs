use crate::Coordinator;
use firemage_mount_types::{Digest, EntryKind};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StagingPins {
    pub source_identity: Option<String>,
    pub guest_identity: Option<String>,
    pub generation: u64,
    pub plan_digest: Digest,
    pub digests: BTreeSet<Digest>,
}

impl Coordinator {
    /// A fresh authoritative plan narrows pins before any content can be reused.
    pub(crate) fn prepare_staging_pins(&mut self) -> io::Result<()> {
        let active = self.progress.active.as_ref().unwrap();
        let plan = &active.plan;
        let desired: BTreeSet<_> = plan
            .operations
            .iter()
            .filter_map(
                |operation| match operation.desired.as_ref().map(|entry| &entry.kind) {
                    Some(EntryKind::File { digest, .. }) => Some(*digest),
                    _ => None,
                },
            )
            .collect();
        let previous = self.journal.staging.remove(&plan.attachment);
        let mut retired = previous
            .as_ref()
            .map(|pins| pins.digests.clone())
            .unwrap_or_default();
        let pins: BTreeSet<_> = previous
            .filter(|pins| {
                pins.source_identity == plan.source_identity
                    && pins.guest_identity == plan.guest_identity
                    && pins.generation == plan.generation
            })
            .map(|pins| pins.digests.intersection(&desired).copied().collect())
            .unwrap_or_default();
        retired.retain(|digest| !pins.contains(digest));
        self.journal.staging.insert(
            plan.attachment.clone(),
            StagingPins {
                source_identity: plan.source_identity.clone(),
                guest_identity: plan.guest_identity.clone(),
                generation: plan.generation,
                plan_digest: active.digest,
                digests: pins,
            },
        );
        self.persist()?;
        if !retired.is_empty() {
            // The fresh plan durably narrowed these references; other owners still protect theirs.
            let live = self.pinned_digests();
            self.collect_content_candidates(&retired, &|digest| live.contains(digest))?;
        }
        Ok(())
    }
    pub(crate) fn pin_staged(&mut self, digest: Digest) -> io::Result<()> {
        let id = &self.progress.active.as_ref().unwrap().plan.attachment;
        let count: usize = self
            .journal
            .staging
            .values()
            .map(|pins| pins.digests.len())
            .sum();
        let pins = self
            .journal
            .staging
            .get_mut(id)
            .ok_or_else(|| io::Error::other("mount staging identity missing"))?;
        if !pins.digests.contains(&digest) && count >= self.limits.max_entries.saturating_mul(2) {
            return Err(io::Error::other(
                "mount staging record quota is occupied by unfinished transfers",
            ));
        }
        pins.digests.insert(digest);
        Ok(())
    }
    pub(crate) fn clear_staging_pins(&mut self, id: &str) -> io::Result<()> {
        if self.journal.staging.remove(id).is_some() {
            self.persist()?;
        }
        Ok(())
    }
}
