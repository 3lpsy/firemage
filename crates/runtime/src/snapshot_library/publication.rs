use crate::{Runtime, catalog_publication::Publication};
use firemage_wire::Snapshot;

impl Runtime {
    /// The caller has moved the archive; retain its catalog lock until metadata and cleanup finish.
    pub(super) fn commit_snapshot_publication(
        &self,
        guard: tokio::sync::OwnedMutexGuard<()>,
        publication: Publication,
        row: firemage_orm::snapshots::Model,
    ) -> tokio::task::JoinHandle<anyhow::Result<Snapshot>> {
        let runtime = self.clone();
        crate::spawn_operation(async move {
            let _guard = guard;
            let target = runtime
                .config
                .snapshot_dir()
                .join(format!("{}.fmsnap", row.id));
            let recorded = async {
                crate::spawn_blocking_operation(move || {
                    std::fs::File::open(&target)?.sync_all()?;
                    std::fs::File::open(target.parent().expect("snapshot directory"))?.sync_all()
                })
                .await??;
                firemage_queries::insert_snapshot(&runtime.db, row.clone()).await
            }
            .await;
            publication.cleanup(&runtime).await;
            recorded?;
            super::catalog::snapshot_view(row)
        })
    }
}

#[cfg(test)]
#[path = "tests/publication_tests.rs"]
mod tests;
