use super::state::{Active, Credentials};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UnlockFailure {
    Locked,
    Changed,
    Expired,
}
impl std::fmt::Display for UnlockFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Locked => "credential is locked for this VM",
            Self::Changed => "credential unlock changed; waiting for its replacement worker",
            Self::Expired => "credential unlock expired",
        })
    }
}
impl std::error::Error for UnlockFailure {}

impl Credentials {
    // Admission checks authority separately from worker lifetime, including during a slow drain.
    pub(super) async fn ensure_active_unlock(&self, active: &Active) -> Result<(), UnlockFailure> {
        let key = (active.vm.clone(), active.identity.clone());
        let locked = self.locked.lock().await;
        if locked.contains(&key) {
            return Err(UnlockFailure::Locked);
        }
        let leases = self.leases.lock().await;
        let lease = leases.get(&key);
        if active.unlock_token.as_deref() != lease.map(|lease| lease.token.as_str())
            || lease.is_some_and(|lease| {
                lease.owner != active.owner || lease.process_start != active.process_start
            })
        {
            return Err(UnlockFailure::Changed);
        }
        let now = std::time::Instant::now();
        if active.expires_at.is_some_and(|deadline| deadline <= now)
            || lease
                .and_then(|lease| lease.expires_at)
                .is_some_and(|deadline| deadline <= now)
        {
            return Err(UnlockFailure::Expired);
        }
        Ok(())
    }
}
