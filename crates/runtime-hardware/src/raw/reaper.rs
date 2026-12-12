use super::state::PhysicalOwner;
use std::{sync::Arc, time::Duration};

impl Drop for PhysicalOwner {
    fn drop(&mut self) {
        let Some(group) = self.group.clone() else {
            return;
        };
        if group.is_empty().unwrap_or(false) {
            return;
        }
        let _ = group.revoke();
        // Runtime shutdown cannot release the hub while a killed adapter still unwinds a kernel ioctl.
        let retained = Arc::new((self.prepared.clone(), group, self._permit.take()));
        retain_until(retained, |retained| {
            while retained.1.ensure_stopped(Duration::from_secs(30)).is_err() {
                std::thread::sleep(Duration::from_secs(1));
            }
            let _ = retained.1.remove();
        });
    }
}

// Keep the resources independent of Tokio and Runtime until the complete worker group has exited.
pub(super) fn retain_until<T: Send + Sync + 'static>(
    retained: Arc<T>,
    wait: impl FnOnce(&T) + Send + 'static,
) {
    let backup = retained.clone();
    let result = std::thread::Builder::new()
        .name("usb-owner-reaper".into())
        .spawn(move || wait(&retained));
    if let Err(error) = result {
        tracing::error!(%error, "retain raw USB ownership until process exit after reaper startup failure");
        // Exhausted thread resources must not turn an unconfirmed worker exit into host restoration.
        std::mem::forget(backup);
    }
}
