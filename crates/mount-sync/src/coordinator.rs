use crate::Journal;
use crate::baselines::Baselines;
use crate::validation::validate;
use firemage_mount_types::{ConflictPolicy, Limits, Revision};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

pub struct Coordinator {
    pub(crate) source_topology: crate::SourceTopology,
    pub(crate) deferred: crate::deferred::Deferred,
    pub(crate) progress: crate::progress::ProgressStore,
    pub(crate) operation: Option<crate::OperationContext>,
    pub(crate) generations: std::collections::BTreeMap<String, u64>,
    pub(crate) root: PathBuf,
    pub(crate) journal: Journal,
    pub(crate) baselines: Baselines,
    pub(crate) limits: Limits,
    pub(crate) policy: ConflictPolicy,
    pub(crate) rate: crate::RateLimiter,
    pub(crate) verified: std::cell::RefCell<BTreeSet<firemage_mount_types::Digest>>,
    pub(crate) object_bytes: std::cell::Cell<u64>,
    pub(crate) objects_dirty: std::cell::Cell<bool>,
    pub(crate) packs: std::cell::RefCell<crate::pack::PackStore>,
    pub(crate) pipeline_pins: Option<crate::pipeline::ContentPins>,
}
impl Coordinator {
    pub fn open(root: &Path, limits: Limits, policy: ConflictPolicy) -> io::Result<Self> {
        limits.ensure_valid().map_err(io::Error::other)?;
        std::fs::create_dir_all(root.join("objects"))?;
        let mut journal = Journal::load(root, &limits)?;
        if journal.staging.len() > 64
            || journal
                .staging
                .values()
                .map(|pins| pins.digests.len())
                .sum::<usize>()
                > limits.max_entries.saturating_mul(2)
            || journal
                .staging
                .keys()
                .any(|id| id.is_empty() || id.len() > 128)
        {
            return Err(io::Error::other(
                "mount staging journal exceeds record limits",
            ));
        }
        if let Some(pending) = &journal.pending {
            validate(&pending.desired, &limits)?;
            if pending.pinned.len() > limits.max_entries.saturating_mul(2) {
                return Err(io::Error::other("mount journal exceeds record limits"));
            }
        }
        let mut baselines = Baselines::open(root, &limits)?;
        // Journals from before per-attachment files carry baselines inline.
        let legacy = std::mem::take(&mut journal.baselines);
        for (id, baseline) in legacy {
            validate(&baseline.source, &limits)?;
            validate(&baseline.guest, &limits)?;
            baselines.put(&id, baseline)?;
        }
        // Older journals stored "source" origins, which carry no information.
        journal.origins.retain(|_, origin| origin != "source");
        let progress = crate::progress::ProgressStore::open(root, &limits)?;
        let packs = crate::pack::PackStore::open(root, limits.max_entries)?;
        let mut coordinator = Self {
            source_topology: Default::default(),
            deferred: Default::default(),
            progress,
            operation: None,
            generations: Default::default(),
            rate: crate::RateLimiter::new(limits.max_bytes_per_second)?,
            root: root.into(),
            journal,
            baselines,
            limits,
            policy,
            verified: Default::default(),
            object_bytes: Self::measure_object_bytes(root)?.into(),
            objects_dirty: Default::default(),
            packs: packs.into(),
            pipeline_pins: None,
        };
        coordinator.resume_content_maintenance()?;
        // Rewrite legacy journals without archived versions before collecting their objects.
        coordinator.persist()?;
        coordinator.collect_objects()?;
        Ok(coordinator)
    }
    /// A changed binding starts fresh; the generation commits with its baseline.
    pub fn set_binding_generation(&mut self, id: &str, generation: u64) {
        if self
            .journal
            .staging
            .get(id)
            .is_some_and(|pins| pins.generation != generation)
        {
            self.journal.staging.remove(id);
        }
        self.generations.insert(id.into(), generation);
    }
    pub fn generations_for(&self, id: &str) -> u64 {
        self.generations.get(id).copied().unwrap_or(0)
    }
    /// Retires temporary capture work without discarding the last synchronization baseline.
    pub fn cancel_staging(&mut self, id: &str) -> io::Result<()> {
        self.clear_staging_pins(id)?;
        self.collect_objects()
    }
    pub fn revision(&self) -> Revision {
        self.journal.revision
    }
    /// The trusted source configuration selects the effect model persisted with each plan.
    /// Set it before operations that can settle legacy progress for this source.
    pub fn set_source_topology(&mut self, topology: crate::SourceTopology) {
        self.source_topology = topology;
    }
    pub fn operation_context(&self) -> Option<crate::OperationContext> {
        self.operation.clone()
    }
    pub fn set_operation_context(&mut self, operation: Option<crate::OperationContext>) {
        self.operation = operation;
    }
    /// Drops an attachment's baseline; its next sync is a first attachment.
    pub fn forget(&mut self, id: &str) -> io::Result<()> {
        self.drop_attachments(|candidate| candidate == id)
    }
    /// Keeps baselines only for `live` attachments, for example the VMs that still attach this mount.
    pub fn retain(&mut self, live: &BTreeSet<String>) -> io::Result<()> {
        self.drop_attachments(|id| !live.contains(id))
    }
    fn drop_attachments(&mut self, is_dropped: impl Fn(&str) -> bool) -> io::Result<()> {
        self.settle_progress()?;
        let owners: Vec<_> = self
            .progress
            .owners
            .keys()
            .filter(|id| is_dropped(id))
            .cloned()
            .collect();
        let pin_count = self.journal.staging.len();
        self.journal.staging.retain(|id, _| !is_dropped(id));
        let retired = !owners.is_empty() || pin_count != self.journal.staging.len();
        for id in owners {
            self.retire_owner(&id)?;
            self.journal.settled.remove(&id);
        }
        let ids: Vec<String> = self
            .baselines
            .ids()
            .filter(|id| is_dropped(id))
            .cloned()
            .collect();
        for id in &ids {
            self.baselines.remove(id)?;
        }
        let before = (self.journal.expired.len(), self.journal.origins.len());
        self.journal.expired.retain(|id| !is_dropped(id));
        self.journal.origins.retain(|_, origin| !is_dropped(origin));
        if !retired
            && ids.is_empty()
            && before == (self.journal.expired.len(), self.journal.origins.len())
        {
            return Ok(());
        }
        self.persist()?;
        self.collect_objects()
    }
    pub(crate) fn persist(&self) -> io::Result<()> {
        self.flush_content()?;
        self.journal.persist(&self.root, &self.limits)
    }
}

#[cfg(test)]
#[path = "tests/coordinator_tests.rs"]
mod tests;
