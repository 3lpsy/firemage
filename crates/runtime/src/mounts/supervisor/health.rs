pub(super) use super::classification::classify;
use super::classification::failure_code;
use super::state::{Entry, Outcome};
use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_mount_types::MountErrorCode;
use firemage_mount_worker::{AttachmentState, SyncResult, WorkerStatus};
use std::time::Duration;
use tokio::time::Instant;

// A fenced operation can still have a cached completion; consume it before reusing its worker.
pub(super) async fn retire(active: &super::state::Inflight) {
    let (client, key) = (active.client.clone(), active.operation.clone());
    let _ = crate::spawn_blocking_operation(move || {
        client.cancel_sync(&key)?;
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if client.poll_sync(&key)?.is_some() {
                return client.acknowledge_sync(&key);
            }
            if std::time::Instant::now() >= deadline {
                return Err(std::io::Error::other("fenced mount completion not retired"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    })
    .await;
}

pub(super) async fn poll(runtime: &Runtime, entry: &mut Entry) {
    if let Some(active) = entry.active.as_ref() {
        let (client, key) = (active.client.clone(), active.operation.clone());
        let result = crate::spawn_blocking_operation(move || client.poll_sync(&key)).await;
        if entry.work.cancelled.is_cancelled() {
            return;
        }
        match result {
            Ok(Ok(Some(result))) => {
                capture_diagnostics(runtime, entry, active.client.clone()).await;
                if let SyncResult::Failed { failure } = &result
                    && let Err(error) = runtime
                        .record_mount_failure(entry.work.id(), &entry.work.row.id, failure)
                        .await
                {
                    tracing::warn!(vm=%entry.work.row.id, mount=entry.work.id(), %error, "mount failure diagnostics could not be saved");
                }
                let (client, key) = (active.client.clone(), active.operation.clone());
                let acknowledged =
                    crate::spawn_blocking_operation(move || client.acknowledge_sync(&key)).await;
                if !matches!(acknowledged, Ok(Ok(()))) {
                    retry(
                        runtime,
                        entry,
                        Health {
                            code: MountErrorCode::SyncRetrying,
                            reconnect: true,
                        },
                    )
                    .await;
                } else {
                    let health = match &result {
                        SyncResult::Failed { failure } => Some(Health {
                            code: failure_code(failure),
                            // Stop periodic work before publishing this operation's failure.
                            reconnect: true,
                        }),
                        _ => None,
                    };
                    completed(runtime, entry, &result, health).await;
                }
            }
            Ok(Ok(None)) => {
                if Instant::now() >= entry.next {
                    capture_diagnostics(runtime, entry, active.client.clone()).await;
                    entry.next = Instant::now() + Duration::from_secs(2);
                }
            }
            _ => {
                retry(
                    runtime,
                    entry,
                    Health {
                        code: MountErrorCode::SyncRetrying,
                        reconnect: true,
                    },
                )
                .await;
            }
        }
    } else if entry.outcome == Outcome::Committed && Instant::now() >= entry.next {
        entry.next = Instant::now() + Duration::from_secs(2);
        if let Some(health) = health(runtime, entry).await {
            retry(runtime, entry, health).await;
        }
    }
}

async fn completed(
    runtime: &Runtime,
    entry: &mut Entry,
    result: &SyncResult,
    health: Option<Health>,
) {
    if matches!(result, SyncResult::Yielded) {
        entry.active = None;
        entry.outcome = Outcome::Pending;
        entry.queued = false;
        entry.next = Instant::now() + Duration::from_secs(1);
        return;
    }
    if let Some(code) = completion_code(result, health.map(|health| health.code)) {
        retry(
            runtime,
            entry,
            Health {
                code,
                reconnect: health.is_some_and(|health| health.reconnect),
            },
        )
        .await;
    } else {
        if entry.outcome == Outcome::Committed {
            tracing::debug!(vm=%entry.work.row.id, mount=entry.work.id(), "mount sync committed");
        } else {
            tracing::info!(vm=%entry.work.row.id, mount=entry.work.id(), after_failures=entry.failures, "mount synced");
        }
        entry.active = None;
        entry.outcome = Outcome::Committed;
        entry.failures = 0;
        entry.work.blocking = false;
        entry.work.deadline = None;
        entry.work.restore = false;
        entry.work.reset_baseline = false;
        entry.next = Instant::now() + Duration::from_secs(2);
    }
}

// A deferred operation can leave its attachment Live; cached health cannot classify it.
pub(super) fn completion_code(
    result: &SyncResult,
    _health: Option<MountErrorCode>,
) -> Option<MountErrorCode> {
    match result {
        SyncResult::Committed { .. } | SyncResult::Yielded => None,
        SyncResult::Deferred { .. } => Some(MountErrorCode::SyncRetrying),
        SyncResult::Failed { failure } => Some(failure_code(failure)),
    }
}

#[derive(Clone, Copy)]
struct Health {
    code: MountErrorCode,
    reconnect: bool,
}

// A retry may replace a writer only after its old session has been fenced and acknowledged.
async fn retry(runtime: &Runtime, entry: &mut Entry, health: Health) {
    let mut code = health.code;
    if health.reconnect {
        let fence = async {
            runtime
                .fence_mount_transfers(&entry.work.row.id, Some(entry.work.id()))
                .await?;
            anyhow::ensure!(
                !runtime
                    .mount_streams
                    .lock()
                    .await
                    .get(&entry.work.row.id)
                    .is_some_and(|ids| ids.iter().any(|id| id == entry.work.id()))
                    && !runtime
                        .mount_leases
                        .lock_checked("mount leases")?
                        .contains_key(&(entry.work.row.id.clone(), entry.work.id().into())),
                "mount reconnect stream retirement was not acknowledged"
            );
            anyhow::Ok(())
        }
        .await;
        if let Err(error) = fence {
            tracing::warn!(vm=%entry.work.row.id, mount=entry.work.id(), error=%format_args!("{error:#}"), "mount reconnect fence failed");
            code = MountErrorCode::BindingUnavailable;
        }
    }
    runtime.publish_mount_failure(&entry.work, code).await;
    entry.retry(code);
    tracing::warn!(vm=%entry.work.row.id, mount=entry.work.id(), code=?code, failures=entry.failures, "mount sync failed; retrying");
}

async fn health(runtime: &Runtime, entry: &Entry) -> Option<Health> {
    let reconnect = || {
        Some(Health {
            code: MountErrorCode::SyncRetrying,
            reconnect: true,
        })
    };
    let client = match runtime.mount_worker_client(entry.work.id()).await {
        Ok(client) => client,
        Err(_) => return reconnect(),
    };
    let status = match crate::spawn_blocking_operation(move || client.status()).await {
        Ok(Ok(status)) => status,
        _ => return reconnect(),
    };
    if let Err(error) = runtime
        .record_mount_diagnostics(entry.work.id(), &status)
        .await
    {
        tracing::warn!(vm=%entry.work.row.id, mount=entry.work.id(), %error, "mount diagnostics could not be saved");
    }
    status_health(&status, &entry.work.row.id)
}

fn status_health(status: &WorkerStatus, vm: &str) -> Option<Health> {
    if status.source_failed {
        return Some(Health {
            code: MountErrorCode::SourceUnavailable,
            reconnect: false,
        });
    }
    if status.attachment_states.get(vm) == Some(&AttachmentState::Failed) {
        return Some(Health {
            code: MountErrorCode::BindingUnavailable,
            reconnect: false,
        });
    }
    if status.attachment_states.get(vm) == Some(&AttachmentState::Disconnected) {
        return Some(Health {
            code: MountErrorCode::SyncRetrying,
            reconnect: true,
        });
    }
    if !status.source_connected || status.source_failed {
        return Some(Health {
            code: MountErrorCode::SourceUnavailable,
            reconnect: false,
        });
    }
    match status.attachment_states.get(vm) {
        Some(AttachmentState::Live) => None,
        Some(AttachmentState::Retrying) if !status.attachment_errors.contains_key(vm) => None,
        other => Some(Health {
            code: MountErrorCode::SyncRetrying,
            reconnect: other.is_none(),
        }),
    }
}

#[cfg(test)]
mod tests;

async fn capture_diagnostics(
    runtime: &Runtime,
    entry: &Entry,
    client: firemage_mount_worker::WorkerClient,
) {
    if let Ok(Ok(status)) = crate::spawn_blocking_operation(move || client.status()).await
        && let Err(error) = runtime
            .record_mount_diagnostics(entry.work.id(), &status)
            .await
    {
        tracing::warn!(vm=%entry.work.row.id, mount=entry.work.id(), %error, "mount diagnostics could not be saved");
    }
}
