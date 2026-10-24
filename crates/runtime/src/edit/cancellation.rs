use crate::Runtime;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;
pub(crate) type Updates = Arc<Mutex<HashMap<String, CancellationToken>>>;
pub(crate) type StopAdmissions = Arc<Mutex<HashMap<String, StopState>>>;
type StopResult = Result<firemage_wire::Vm, String>;
pub(crate) struct StopState {
    count: usize,
    operation: firemage_wire::VmStopOperation,
    result: tokio::sync::watch::Sender<Option<StopResult>>,
}

pub(crate) struct StopAdmission {
    stops: StopAdmissions,
    id: String,
    leader: bool,
    operation_id: String,
    result: tokio::sync::watch::Receiver<Option<StopResult>>,
}
impl Drop for StopAdmission {
    fn drop(&mut self) {
        let mut stops = self.stops.lock().expect("stop admissions");
        if let Some(count) = stops.get_mut(&self.id)
            && count.operation.id == self.operation_id
        {
            if self.leader && count.result.borrow().is_none() {
                count.result.send_replace(Some(Err(
                    "Stop task ended before completion; refresh to recover".into(),
                )));
            }
            count.count -= 1;
            if count.count == 0 {
                stops.remove(&self.id);
            }
        }
    }
}

impl StopAdmission {
    pub(crate) fn is_leader(&self) -> bool {
        self.leader
    }
    pub(crate) async fn wait(&mut self) -> anyhow::Result<firemage_wire::Vm> {
        loop {
            if let Some(result) = self.result.borrow().clone() {
                return result.map_err(anyhow::Error::msg);
            }
            self.result.changed().await?;
        }
    }
    pub(crate) fn complete(&self, result: &anyhow::Result<firemage_wire::Vm>) {
        if let Some(state) = self.stops.lock().expect("stop admissions").get(&self.id)
            && state.operation.id == self.operation_id
        {
            state.result.send_replace(Some(
                result
                    .as_ref()
                    .cloned()
                    .map_err(|error| format!("{error:#}")),
            ));
        }
    }
}

pub(crate) struct UpdateAdmission {
    updates: Updates,
    id: String,
}
impl Drop for UpdateAdmission {
    fn drop(&mut self) {
        self.updates.lock().expect("live updates").remove(&self.id);
    }
}

impl Runtime {
    // Admission and cancellation share this lock so Stop cannot miss a newly registered edit.
    pub(crate) fn begin_stop(&self, id: &str) -> (StopAdmission, bool) {
        let mut stops = self.stop_admissions.lock().expect("stop admissions");
        if stops
            .get(id)
            .is_some_and(|state| state.result.borrow().is_some())
        {
            stops.remove(id);
        }
        let state = stops.entry(id.into()).or_insert_with(|| StopState {
            count: 0,
            operation: firemage_wire::VmStopOperation {
                id: uuid::Uuid::new_v4().to_string(),
                started_at_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
                    .try_into()
                    .unwrap_or(u64::MAX),
                phase: firemage_wire::VmStopPhase::Queued,
            },
            result: tokio::sync::watch::channel(None).0,
        });
        state.count += 1;
        let leader = state.count == 1;
        let result = state.result.subscribe();
        let operation_id = state.operation.id.clone();
        let cancelled = leader && self.cancel_live_update(id);
        drop(stops);
        if leader {
            self.cancel_mount_admissions(id);
        }
        (
            StopAdmission {
                stops: self.stop_admissions.clone(),
                id: id.into(),
                leader,
                operation_id,
                result,
            },
            cancelled,
        )
    }

    pub(crate) fn set_stop_phase(&self, id: &str, phase: firemage_wire::VmStopPhase) {
        if let Some(state) = self
            .stop_admissions
            .lock()
            .expect("stop admissions")
            .get_mut(id)
        {
            state.operation.phase = phase;
        }
    }
    pub fn pending_stop_ids(&self) -> Vec<String> {
        self.stop_admissions
            .lock()
            .expect("stop admissions")
            .iter()
            .filter(|(_, state)| state.result.borrow().is_none())
            .map(|(id, _)| id.clone())
            .collect()
    }
    pub fn view_current(&self, row: firemage_orm::vms::Model) -> anyhow::Result<firemage_wire::Vm> {
        let stop = self
            .stop_admissions
            .lock()
            .expect("stop admissions")
            .get(&row.id)
            .filter(|state| state.result.borrow().is_none())
            .map(|state| state.operation.clone());
        let shutdown = if stop.is_none() {
            self.shutdown_operation(&row)?
        } else {
            None
        };
        let mut vm = crate::view(row)?;
        vm.shutdown_operation = shutdown;
        if let Some(operation) = stop {
            vm.state = firemage_wire::VmState::Stopping;
            vm.stop_operation = Some(operation);
        }
        Ok(vm)
    }

    pub(crate) fn begin_live_update(&self, id: &str) -> anyhow::Result<UpdateAdmission> {
        let stops = self.stop_admissions.lock().expect("stop admissions");
        anyhow::ensure!(!stops.contains_key(id), "VM Stop is in progress");
        self.live_updates
            .lock()
            .expect("live updates")
            .insert(id.into(), CancellationToken::new());
        Ok(UpdateAdmission {
            updates: self.live_updates.clone(),
            id: id.into(),
        })
    }
    pub(crate) fn live_update_token(&self, id: &str) -> CancellationToken {
        self.live_updates
            .lock()
            .expect("live updates")
            .get(id)
            .cloned()
            .unwrap_or_default()
    }
    pub(crate) fn cancel_live_update(&self, id: &str) -> bool {
        if let Some(token) = self.live_updates.lock().expect("live updates").get(id) {
            token.cancel();
            true
        } else {
            false
        }
    }
    pub(crate) fn ensure_live_update_active(&self, id: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self
                .stop_admissions
                .lock()
                .expect("stop admissions")
                .contains_key(id),
            "VM Stop is in progress"
        );
        anyhow::ensure!(
            !self
                .live_updates
                .lock()
                .expect("live updates")
                .get(id)
                .is_some_and(|token| token.is_cancelled()),
            "live update cancelled by Stop or access revocation"
        );
        Ok(())
    }
}
