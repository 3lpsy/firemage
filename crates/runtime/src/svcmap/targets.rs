use super::{
    broker::close_lease,
    state::{Session, Target},
};
use std::collections::BTreeMap;

impl Target {
    pub(super) fn is_same_instance(&self, other: &Self) -> bool {
        self.vm_id == other.vm_id
            && self.run_id == other.run_id
            && self.pid == other.pid
            && self.process_start == other.process_start
            && self.gateway == other.gateway
            && self.address == other.address
            && self.port == other.port
    }
}

// Retain cancellation identity for unchanged targets; a removed generation never becomes live again.
fn replace(
    current: &mut BTreeMap<String, Target>,
    mut next: BTreeMap<String, Target>,
) -> Vec<Target> {
    let mut removed = Vec::new();
    for (route, previous) in current.iter() {
        if let Some(target) = next.get_mut(route)
            && target.is_same_instance(previous)
            && !previous.cancel.is_cancelled()
        {
            *target = previous.clone();
        } else {
            previous.cancel.cancel();
            previous.tasks.close();
            removed.push(previous.clone());
        }
    }
    *current = next;
    removed
}

impl Session {
    pub(super) async fn replace_targets(&self, next: BTreeMap<String, Target>) {
        let (removed, stopped) = {
            let mut targets = self.targets.lock().expect("service targets");
            let stopped = replace(&mut targets, next);
            let mut leases = self.leases.lock().expect("service leases");
            let ids = leases
                .iter()
                .filter(|(_, lease)| lease.context.target.cancel.is_cancelled())
                .map(|(id, _)| *id)
                .collect::<Vec<_>>();
            (
                ids.into_iter()
                    .filter_map(|id| leases.remove(&id).map(|lease| (id, lease)))
                    .collect::<Vec<_>>(),
                stopped,
            )
        };
        let mut cleanup = Vec::new();
        for (id, lease) in removed {
            self.finish_observation(id, "cancelled");
            cleanup.push(tokio::spawn(close_lease(lease)));
        }
        for task in cleanup {
            let _ = task.await;
        }
        for target in stopped {
            target.tasks.wait().await;
        }
    }

    pub(super) async fn revoke_vm(&self, id: &str) {
        let next = self
            .targets
            .lock()
            .expect("service targets")
            .iter()
            .filter(|(_, target)| target.vm_id != id)
            .map(|(route, target)| (route.clone(), target.clone()))
            .collect();
        self.replace_targets(next).await;
    }
}

#[cfg(test)]
#[path = "tests/target_tests.rs"]
mod tests;
