use crate::Coordinator;
use std::io;

impl Coordinator {
    /// Refuses a source tree other than the one the baselines describe unless `rebind` is set.
    /// Accepting a new tree drops every baseline, so each VM's next sync is a first attachment.
    pub fn ensure_source_identity(
        &mut self,
        identity: Option<&str>,
        rebind: bool,
    ) -> io::Result<()> {
        if identity.is_some_and(|identity| !firemage_mount_types::is_tree_identity(identity)) {
            return Err(io::Error::other("invalid source identity"));
        }
        self.settle_progress()?;
        if self.journal.source_identity.as_deref() == identity {
            return Ok(());
        }
        // Without baselines nothing could be applied to the wrong tree, so any source is accepted.
        if self.journal.source_identity.is_some() && !rebind && !self.baselines.is_empty() {
            return Err(io::Error::other(
                "this directory is not the source this mount last synchronized; connect the \
                 original directory, or reconnect with --rebind to start over from this one",
            ));
        }
        let owners: Vec<_> = self.progress.owners.keys().cloned().collect();
        for id in owners {
            self.retire_owner(&id)?;
        }
        self.journal.settled.clear();
        self.journal.staging.clear();
        let ids: Vec<String> = self.baselines.ids().cloned().collect();
        for id in &ids {
            self.baselines.remove(id)?;
        }
        self.journal.expired.clear();
        self.journal.origins.clear();
        self.journal.source_identity = identity.map(Into::into);
        self.persist()?;
        self.collect_objects()
    }
}
