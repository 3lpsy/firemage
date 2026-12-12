use crate::Runtime;
use firemage_logging::WorkerVms;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

/// One binding per mount worker label (the mount id), kept for the process: replacing one
/// would drop the old binding and untie the new.
static BOUND: LazyLock<Mutex<HashMap<String, WorkerVms>>> = LazyLock::new(Mutex::default);

impl Runtime {
    /// Routes mount `id`'s worker lines and exit to the logs of the VMs that attach it.
    pub(super) async fn refresh_mount_worker_logs(&self, id: &str) -> anyhow::Result<()> {
        let vms = firemage_queries::mount_references(&self.db, id)
            .await?
            .into_iter()
            .map(|reference| reference.vm_id)
            .collect::<Vec<_>>();
        let mut bound = BOUND.lock().unwrap_or_else(PoisonError::into_inner);
        match bound.get(id) {
            Some(binding) => binding.set(&vms),
            None => {
                let binding =
                    WorkerVms::bind("mount", id, firemage_vm_log_layer::VmLogSource::Mount, &vms);
                bound.insert(id.to_owned(), binding);
            }
        }
        Ok(())
    }

    /// The VMs attaching mount `id` as a `vm` field value, so a mount-wide event reaches each
    /// one's log; empty when none attach it or the lookup fails.
    pub(crate) async fn mount_vm_field(&self, id: &str) -> String {
        firemage_queries::mount_references(&self.db, id)
            .await
            .map(|references| {
                let ids: Vec<_> = references.into_iter().map(|r| r.vm_id).collect();
                ids.join(",")
            })
            .unwrap_or_default()
    }
}
