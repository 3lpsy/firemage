use std::{
    future::Future,
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::sync::Notify;
use tracing::Instrument;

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
impl Inner {
    fn state(&self) -> anyhow::Result<MutexGuard<'_, State>> {
        self.state.lock().map_err(|_| {
            anyhow::anyhow!("operation admission state is poisoned; restart the server")
        })
    }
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
        let mut state = self.0.state()?;
        if let Ok(permit) = OPERATION.try_with(Clone::clone)
            && Arc::ptr_eq(&permit.0.0, &self.0)
        {
            return Ok(permit);
        }
        if state.frozen {
            return Err(firemage_errors::unavailable!(
                "server update in progress; retry after restart"
            ));
        }
        state.active += 1;
        Ok(OperationPermit(Arc::new(Lease(self.0.clone()))))
    }
    pub async fn freeze(&self) -> anyhow::Result<UpdateFreeze> {
        {
            let mut state = self.0.state()?;
            firemage_errors::ensure_state!(!state.frozen, "another server update is in progress");
            state.frozen = true;
        }
        let freeze = UpdateFreeze(self.0.clone());
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let changed = self.0.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if self.0.state()?.active == 0 {
                    return Ok::<_, anyhow::Error>(());
                }
                changed.await;
            }
        })
        .await
        .map_err(|_| {
            firemage_errors::unavailable!(
                "active server operations did not finish; retry the update later"
            )
        })??;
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
        if let Ok(mut state) = self.0.state.lock() {
            state.active -= 1;
        }
        self.0.changed.notify_waiters();
    }
}
impl Drop for UpdateFreeze {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.frozen = false;
        }
        self.0.changed.notify_waiters();
    }
}
/// Finite detached mutations retain their request admission even after client cancellation.
/// The task runs in the caller's span and trace, so a VM's span keeps routing its events.
pub fn spawn_operation<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let permit = OPERATION.try_with(Clone::clone).ok();
    tokio::spawn(firemage_trace_context::in_current_context(
        async move {
            match permit {
                Some(permit) => permit.scope(future).await,
                None => future.await,
            }
        }
        .in_current_span(),
    ))
}
/// Blocking filesystem work keeps admission until the worker actually finishes.
pub fn spawn_blocking_operation<F, R>(work: F) -> tokio::task::JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let permit = OPERATION.try_with(Clone::clone).ok();
    let span = tracing::Span::current();
    let work = firemage_trace_context::in_current_context_blocking(work);
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        span.in_scope(work)
    })
}
/// Runs `future` detached under a fresh admission of `host`, refused while an update is frozen,
/// in the caller's span and trace.
pub fn spawn_admitted<F>(
    host: &dyn crate::Core,
    future: F,
) -> anyhow::Result<tokio::task::JoinHandle<F::Output>>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    Ok(tokio::spawn(firemage_trace_context::in_current_context(
        host.admit_operation()?.scope(future).in_current_span(),
    )))
}

#[cfg(test)]
mod tests;
