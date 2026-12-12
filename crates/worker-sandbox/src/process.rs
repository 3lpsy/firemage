#![allow(unsafe_code)]
use std::process::Child;

/// A launched worker. Dropping it kills and reaps the child.
pub struct WorkerProcess {
    pub child: Child,
    /// The worker's stderr in the parent's log; `None` for processes spawned elsewhere.
    pub relay: Option<firemage_logging::StderrRelay>,
}
impl WorkerProcess {
    /// Transfers waiting responsibility to an owned reaper; dropping the returned Child never waits.
    pub fn into_child(self) -> Child {
        let mut process = std::mem::ManuallyDrop::new(self);
        drop(process.relay.take());
        // Only the Child is left; suppress the blocking Drop while moving it out.
        unsafe { std::ptr::read(&process.child) }
    }

    /// Logs how the worker ended, once it has exited or been killed; see
    /// `StderrRelay::report_exit`.
    pub async fn report_exit(&mut self, is_requested: bool) {
        let status = self.child.try_wait().ok().flatten();
        if let Some(relay) = &self.relay {
            relay.report_exit(status, is_requested).await;
        }
    }
}
impl std::ops::Deref for WorkerProcess {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.child
    }
}
impl std::ops::DerefMut for WorkerProcess {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.child
    }
}
impl Drop for WorkerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
