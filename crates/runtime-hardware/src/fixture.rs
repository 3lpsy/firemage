use crate::Hardware;

impl Hardware {
    /// The inventory backends have started.
    pub fn is_started(&self) -> bool {
        self.backends.get().is_some()
    }
    /// The reconcile loop is running.
    pub async fn is_reconciling(&self) -> bool {
        self.task.lock().await.is_some()
    }
    /// Some VM holds a hardware session.
    pub async fn is_attached(&self) -> bool {
        !self.sessions.lock().await.is_empty()
    }
}
