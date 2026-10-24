use super::state::{Lease, Session, Target};
use firemage_svcmap_worker::{Broker, ServiceObservation};
use std::{io, net::TcpStream, os::fd::AsRawFd, sync::atomic::Ordering};

pub(super) fn failure(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}
impl Session {
    pub(super) async fn target(&self, route: &str, generation: u64) -> io::Result<Target> {
        if !self.active.load(Ordering::Acquire) || generation != self.generation {
            return Err(failure("service generation is inactive"));
        }
        let map = firemage_queries::service_map(&self.db, &self.owner, &self.id)
            .await
            .map_err(failure)?;
        if map.revision != self.revision.load(Ordering::Acquire) {
            return Err(failure("service map changed"));
        }
        let target = self
            .targets
            .lock()
            .expect("service targets")
            .get(route)
            .ok_or_else(|| failure("service target is unavailable"))?
            .clone();
        if self
            .blocked_vms
            .lock()
            .expect("service blocked VMs")
            .contains(&target.vm_id)
        {
            return Err(failure("service VM is suspended"));
        }
        let row = firemage_queries::vm(&self.db, &self.owner, &target.vm_id)
            .await
            .map_err(failure)?;
        if row.state != "running"
            || row.pid != Some(target.pid)
            || row.process_start.as_deref() != Some(&target.process_start)
            || !crate::process::is_alive(target.pid, &target.process_start)
        {
            return Err(failure("service target is not running"));
        }
        let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec).map_err(failure)?;
        if !spec
            .services
            .iter()
            .any(|binding| binding.service_map_id == self.id && binding.route_id == route)
        {
            return Err(failure("service route detached"));
        }
        let run = firemage_queries::active_run(&self.db, &self.owner, &target.vm_id)
            .await
            .map_err(failure)?;
        if run.map(|run| run.id) != target.run_id {
            return Err(failure("service run changed"));
        }
        if !self.active.load(Ordering::Acquire)
            || target.cancel.is_cancelled()
            || self
                .blocked_vms
                .lock()
                .expect("service blocked VMs")
                .contains(&target.vm_id)
        {
            return Err(failure("service generation was revoked"));
        }
        Ok(target)
    }
    pub(super) async fn revoke(&self) {
        self.active.store(false, Ordering::Release);
        self.cancel.cancel();
        for target in self.targets.lock().expect("service targets").values() {
            target.cancel.cancel();
        }
        let leases = std::mem::take(&mut *self.leases.lock().expect("service leases"));
        let cleanup = leases
            .into_values()
            .map(|lease| tokio::spawn(close_lease(lease)))
            .collect::<Vec<_>>();
        for task in cleanup {
            let _ = task.await;
        }
    }
}

#[async_trait::async_trait]
impl Broker for Session {
    async fn connect(
        &self,
        route: &str,
        generation: u64,
        connection: u64,
    ) -> io::Result<TcpStream> {
        use tracing::Instrument;
        self.connect_stream(route, generation, connection)
            .instrument(
                tracing::debug_span!("service_connection", service_map = %self.id,
                route, generation, id = connection, vm = tracing::field::Empty),
            )
            .await
    }
    fn release(&self, connection: u64) {
        self.finish_observation(connection, "process-exit");
        if let Some(lease) = self
            .leases
            .lock()
            .expect("service leases")
            .remove(&connection)
        {
            tracing::debug!(service_map = %self.id, route = %lease.context.route_id,
                vm = %lease.context.target.vm_id, generation = self.generation,
                id = connection, stage = "lease_released", "service connection stage completed");
            let mut closed = self.closed.lock().expect("closed service leases");
            closed.push_back((connection, lease.context.clone()));
            while closed.len() > 256 {
                closed.pop_front();
            }
            tokio::spawn(close_lease(lease));
        }
    }
    fn observe(&self, event: ServiceObservation) {
        self.record(event);
    }
}
pub(super) async fn close_lease(lease: Lease) {
    let _ = tokio::spawn(async move {
        unsafe {
            libc::shutdown(lease.socket.as_raw_fd(), libc::SHUT_RDWR);
        }
        super::pending::revoke(&lease.context.target.vm_id, &lease.context.id).await;
        drop(lease);
    })
    .await;
}
pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}
