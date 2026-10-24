use std::{
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::sync::Notify;

#[derive(Default)]
struct State {
    frozen: bool,
    active: usize,
}
#[derive(Default)]
struct Inner {
    state: Mutex<State>,
    changed: Notify,
}
#[derive(Clone, Default)]
pub struct OperationGate(Arc<Inner>);
#[derive(Clone)]
pub struct OperationPermit(Arc<Lease>);
struct Lease(Arc<Inner>);
pub struct UpdateFreeze(Arc<Inner>);

tokio::task_local! { static OPERATION: OperationPermit; }

impl OperationGate {
    pub fn enter(&self) -> anyhow::Result<OperationPermit> {
        if let Ok(permit) = OPERATION.try_with(Clone::clone)
            && Arc::ptr_eq(&permit.0.0, &self.0)
        {
            return Ok(permit);
        }
        let mut state = self.0.state.lock().unwrap();
        anyhow::ensure!(
            !state.frozen,
            "server update in progress; retry after restart"
        );
        state.active += 1;
        Ok(OperationPermit(Arc::new(Lease(self.0.clone()))))
    }
    pub async fn freeze(&self) -> anyhow::Result<UpdateFreeze> {
        {
            let mut state = self.0.state.lock().unwrap();
            anyhow::ensure!(!state.frozen, "another server update is in progress");
            state.frozen = true;
        }
        let freeze = UpdateFreeze(self.0.clone());
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let changed = self.0.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if self.0.state.lock().unwrap().active == 0 {
                    break;
                }
                changed.await;
            }
        })
        .await
        .map_err(|_| {
            anyhow::anyhow!("active server operations did not finish; retry the update later")
        })?;
        Ok(freeze)
    }
}
impl OperationPermit {
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        OPERATION.scope(self, future).await
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().active -= 1;
        self.0.changed.notify_waiters();
    }
}
impl Drop for UpdateFreeze {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().frozen = false;
    }
}
/// Finite detached mutations retain their request admission even after client cancellation.
pub fn spawn_operation<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let permit = OPERATION.try_with(Clone::clone).ok();
    tokio::spawn(async move {
        match permit {
            Some(permit) => permit.scope(future).await,
            None => future.await,
        }
    })
}
/// Blocking filesystem work keeps admission until the worker actually finishes.
pub fn spawn_blocking_operation<F, R>(work: F) -> tokio::task::JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let permit = OPERATION.try_with(Clone::clone).ok();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
}

impl crate::Runtime {
    pub(crate) fn spawn_operation<F>(
        &self,
        future: F,
    ) -> anyhow::Result<tokio::task::JoinHandle<F::Output>>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        Ok(tokio::spawn(self.admit_operation()?.scope(future)))
    }

    pub fn admit_operation(&self) -> anyhow::Result<OperationPermit> {
        self.operations.enter()
    }
    pub async fn freeze_for_update(&self) -> anyhow::Result<UpdateFreeze> {
        self.operations.freeze().await
    }
    pub async fn update_vm_blockers(&self) -> anyhow::Result<Vec<String>> {
        let mut blocked = 0usize;
        for row in firemage_queries::vms(&self.db, None).await? {
            if !matches!(row.state.as_str(), "defined" | "stopped" | "failed")
                || self.ensure_stopped_process(&row).await.is_err()
            {
                blocked += 1;
            }
        }
        Ok(if blocked == 0 {
            Vec::new()
        } else {
            vec![format!(
                "Stop all VMs before updating ({blocked} active or unconfirmed)."
            )]
        })
    }
}

#[cfg(test)]
#[path = "tests/update_admission_tests.rs"]
mod tests;
