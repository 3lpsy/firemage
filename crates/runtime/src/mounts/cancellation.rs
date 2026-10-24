use super::manager::call;
use crate::Runtime;
use std::{
    collections::{BTreeSet, HashMap},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

#[derive(Clone)]
pub(crate) struct Control {
    pub(crate) cancellation: firemage_mount_worker::WorkerCancellation,
    pub(crate) worker: Weak<Mutex<firemage_mount_worker::WorkerHandle>>,
}
pub(crate) type Cancellations = Arc<Mutex<HashMap<String, Control>>>;
#[derive(Clone)]
pub(crate) struct Lease {
    stream: Arc<UnixStream>,
}
pub(crate) type Leases = Arc<Mutex<HashMap<(String, String), Lease>>>;

impl Runtime {
    pub(crate) fn begin_live_mount_phase(&self, vm: &str) {
        self.live_mount_deadlines
            .lock()
            .expect("mount phase deadlines")
            .insert(
                vm.into(),
                tokio::time::Instant::now() + Duration::from_secs(60),
            );
    }
    pub(crate) fn end_live_mount_phase(&self, vm: &str) {
        self.live_mount_deadlines
            .lock()
            .expect("mount phase deadlines")
            .remove(vm);
    }
    pub(crate) fn live_mount_deadline(&self, vm: &str) -> tokio::time::Instant {
        self.live_mount_deadlines
            .lock()
            .expect("mount phase deadlines")
            .get(vm)
            .copied()
            .unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(60))
    }
    // Cancellation and lease insertion serialize against the fence's snapshot of live streams.
    pub(crate) fn track_cancelled_mount_stream(
        &self,
        vm: &str,
        mount: &str,
        stream: &UnixStream,
        cancelled: &tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<()> {
        let mut leases = self.mount_leases.lock().expect("mount leases");
        anyhow::ensure!(
            !cancelled.is_cancelled(),
            "mount stream admission cancelled"
        );
        leases.insert(
            (vm.into(), mount.into()),
            Lease {
                stream: Arc::new(stream.try_clone()?),
            },
        );
        Ok(())
    }
    pub(crate) fn untrack_mount_stream(&self, vm: &str, mount: &str) {
        if let Some(lease) = self
            .mount_leases
            .lock()
            .expect("mount leases")
            .remove(&(vm.into(), mount.into()))
        {
            let _ = lease.stream.shutdown(Shutdown::Both);
        }
    }
    /// Socket shutdown precedes command locks; detach acknowledges the last possible writer.
    pub(crate) async fn fence_mount_transfers(
        &self,
        vm: &str,
        mount: Option<&str>,
    ) -> anyhow::Result<()> {
        let mut ids = self
            .live_mounts
            .lock()
            .expect("live mount updates")
            .get(vm)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect::<BTreeSet<_>>();
        {
            let leases = self.mount_leases.lock().expect("mount leases");
            for ((owner, id), lease) in leases
                .iter()
                .filter(|((owner, id), _)| owner == vm && mount.is_none_or(|mount| mount == id))
            {
                let _ = owner;
                let _ = lease.stream.shutdown(Shutdown::Both);
                ids.insert(id.clone());
            }
        }
        if let Some(mount) = mount {
            ids.retain(|id| id == mount);
            ids.insert(mount.into());
        }
        let mut pending = self
            .mount_worker_cancellations
            .lock()
            .expect("mount worker cancellations")
            .iter()
            .filter(|(id, _)| ids.contains(*id))
            .map(|(id, control)| (id.clone(), control.clone()))
            .collect::<HashMap<_, _>>();
        let mut detached = tokio::task::JoinSet::new();
        for (id, control) in &pending {
            let (id, vm, worker) = (id.clone(), vm.to_owned(), control.worker.upgrade());
            detached.spawn(async move {
                let result = match worker {
                    Some(worker) => call(worker, move |handle| handle.detach(&vm)).await,
                    None => Err(anyhow::anyhow!("mount worker handle unavailable")),
                };
                (id, result)
            });
        }
        for id in acknowledged(&mut detached, Duration::from_secs(2)).await {
            pending.remove(&id);
            self.untrack_mount_stream(vm, &id);
            if let Some(streams) = self.mount_streams.lock().await.get_mut(vm) {
                streams.retain(|mount| mount != &id);
            }
        }
        for (id, control) in &pending {
            control.cancellation.terminate()?;
            self.disconnect_mount_worker_streams(id).await;
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        loop {
            let mut settled = true;
            for control in pending.values() {
                settled &= control.cancellation.is_exited()?;
            }
            if settled {
                return Ok(());
            }
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "mount writer exit could not be confirmed; workload remains frozen"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub(super) async fn disconnect_mount_worker_streams(&self, mount: &str) {
        self.mount_leases
            .lock()
            .expect("mount leases")
            .retain(|(_, id), lease| {
                if id != mount {
                    return true;
                }
                let _ = lease.stream.shutdown(Shutdown::Both);
                false
            });
        for streams in self.mount_streams.lock().await.values_mut() {
            streams.retain(|id| id != mount);
        }
    }
}

async fn acknowledged(
    tasks: &mut tokio::task::JoinSet<(String, anyhow::Result<()>)>,
    grace: Duration,
) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + grace;
    let mut settled = Vec::new();
    while !tasks.is_empty() {
        let Ok(Some(result)) = tokio::time::timeout_at(deadline, tasks.join_next()).await else {
            break;
        };
        if let Ok((id, Ok(()))) = result {
            settled.push(id);
        }
    }
    settled
}

#[cfg(test)]
#[path = "tests/cancellation_tests.rs"]
mod tests;
