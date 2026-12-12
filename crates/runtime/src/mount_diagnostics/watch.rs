use crate::Runtime;
use firemage_mount_types::{MountDiagnosticSnapshot, MountDiagnostics, MountIssueWatch};

pub(super) fn pending(
    value: &MountDiagnostics,
    snapshot: Option<&MountDiagnosticSnapshot>,
) -> Option<MountIssueWatch> {
    let watch = MountIssueWatch::from_retained(&value.retained);
    let digest = watch.digest();
    if snapshot.and_then(|snapshot| snapshot.watched_issue_set.as_deref()) == Some(digest.as_str())
        || watch.issues.is_empty()
            && snapshot
                .and_then(|snapshot| snapshot.watched_issue_set.as_ref())
                .is_none()
    {
        None
    } else {
        Some(watch)
    }
}

impl Runtime {
    pub(super) async fn register_mount_issue_watches(
        &self,
        mount: &str,
        watches: Vec<(String, MountIssueWatch)>,
    ) {
        if watches.is_empty() {
            return;
        }
        let vm = watches
            .iter()
            .map(|(vm, _)| vm.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let client = match self.mount_worker_client(mount).await {
            Ok(client) => client,
            Err(error) => {
                tracing::debug!(mount, vm, log_source = "mount", %error, "mount diagnostic watches await an available worker");
                return;
            }
        };
        let owned = mount.to_owned();
        let outcome = crate::mount_status::blocking::read(move || {
            for (vm, watch) in watches {
                if let Err(error) = client.watch_diagnostics(&vm, watch) {
                    tracing::debug!(mount = %owned, vm, log_source = "mount", %error, "mount diagnostic watch was not acknowledged");
                    if client.is_failed() { break; }
                }
            }
            Ok(())
        }).await;
        if let Err(error) = outcome {
            tracing::debug!(mount, vm, log_source = "mount", %error, "mount diagnostic watch registration deferred");
        }
    }
}
