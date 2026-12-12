use super::WorkerLabel;
use firemage_vm_log_layer::VmLogSource;
use std::{
    collections::HashMap,
    fmt::Display,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

/// The VMs and source each bound worker's lines go to, keyed by its label's kind and id.
static BOUND: LazyLock<Mutex<HashMap<(&'static str, String), Bound>>> =
    LazyLock::new(Mutex::default);

#[derive(Clone)]
pub(super) struct Bound {
    pub(super) vms: Arc<str>,
    pub(super) source: &'static str,
}

/// Ties a worker's relayed lines, dropped-line warnings and exit report to the VMs it serves,
/// until dropped. Keyed by the worker's `WorkerLabel` kind and id: one binding per worker, held
/// until after `report_exit`.
#[must_use = "dropping the binding unties the worker at once"]
pub struct WorkerVms {
    kind: &'static str,
    id: String,
    source: VmLogSource,
}

impl WorkerVms {
    pub fn bind<V: Display>(
        kind: &'static str,
        id: impl Into<String>,
        source: VmLogSource,
        vms: impl IntoIterator<Item = V>,
    ) -> Self {
        let binding = Self {
            kind,
            id: id.into(),
            source,
        };
        binding.set(vms);
        binding
    }

    /// Replaces the VMs as attachments change; with none, lines reach only the daemon log.
    pub fn set<V: Display>(&self, vms: impl IntoIterator<Item = V>) {
        let vms = vms
            .into_iter()
            .map(|vm| vm.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let mut bound = lock();
        let key = (self.kind, self.id.clone());
        if vms.is_empty() {
            bound.remove(&key);
        } else {
            let source = self.source.as_str();
            bound.insert(
                key,
                Bound {
                    vms: vms.into(),
                    source,
                },
            );
        }
    }
}

impl Drop for WorkerVms {
    fn drop(&mut self) {
        lock().remove(&(self.kind, std::mem::take(&mut self.id)));
    }
}

/// The VMs `label`'s worker is bound to, if any.
pub(super) fn bound(label: &WorkerLabel) -> Option<Bound> {
    lock().get(&(label.kind, label.id.clone())).cloned()
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<(&'static str, String), Bound>> {
    BOUND.lock().unwrap_or_else(PoisonError::into_inner)
}
