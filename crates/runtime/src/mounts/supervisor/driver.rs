use super::health::{classify, poll, retire};
use super::state::{Entry, Inflight, Outcome, Work};
use crate::Runtime;
use firemage_mount_types::MountErrorCode;
use firemage_orm::vms;
use firemage_wire::VmSpec;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, mpsc, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

type Admitted = (Work, anyhow::Result<Inflight>);

pub(super) async fn run(
    runtime: Runtime,
    row: vms::Model,
    _spec: VmSpec,
    cancelled: CancellationToken,
    mut commands: mpsc::Receiver<Vec<Work>>,
    states: watch::Sender<BTreeMap<String, (String, Outcome)>>,
) -> anyhow::Result<()> {
    let (setup, input) = mpsc::channel::<Work>(32);
    let input = Arc::new(Mutex::new(input));
    let (results, mut admitted) = mpsc::channel::<Admitted>(32);
    let mut workers = Vec::new();
    for _ in 0..4 {
        let (runtime, input, results, token) = (
            runtime.clone(),
            input.clone(),
            results.clone(),
            cancelled.clone(),
        );
        workers.push(tokio::spawn(async move {
            loop {
                let mut job = tokio::select! {
                    _ = token.cancelled() => break,
                    job = async {input.lock().await.recv().await} => match job {Some(job)=>job, None=>break},
                };
                let cancelled = job.cancelled.clone();
                let result = runtime.admit_mount_work(&mut job, cancelled).await;
                if results.send((job, result)).await.is_err() { break; }
            }
        }.in_current_span()));
    }
    drop(results);
    let mut entries = BTreeMap::<String, Entry>::new();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let result: anyhow::Result<()> = async { loop {
        tokio::select! {
            _ = cancelled.cancelled() => break,
            queued = commands.recv() => {
                let Some(queued) = queued else {break};
                for work in queued {
                    if let Some(previous) = entries.get(work.id()) {
                        if previous.work.is_same_binding(&work) && work.deadline.is_none() { continue; }
                        previous.work.cancelled.cancel();
                        runtime.fence_mount_transfers(&row.id, Some(work.id())).await?;
                        if let Some(active) = &previous.active {retire(active).await;}
                    }
                    let id = work.id().to_owned();
                    let replacement = Entry::replacement(work, entries.get(&id));
                    entries.insert(id, replacement);
                }
                anyhow::ensure!(entries.len() <= 32, "too many mount supervisor bindings");
            }
            result = admitted.recv() => {
                if let Some((work, result)) = result {
                    let Some(entry) = finish_admission(&mut entries, &work) else {
                        if let Ok(active) = result {
                            retire(&active).await;
                        }
                        continue;
                    };
                    match result {
                        Ok(active) => {
                            tracing::debug!(mount = work.id(), "mount sync admitted");
                            entry.active = Some(active);
                        }
                        Err(error) => {
                            tracing::warn!(vm=%row.id, mount=work.id(), error=%format_args!("{error:#}"), "mount admission failed");
                            let code = classify(&error);
                            let failure = firemage_mount_worker::WorkerFailure {
                                kind: match code {
                                    MountErrorCode::SyncRetrying => firemage_mount_worker::FailureKind::Retryable,
                                    MountErrorCode::SourceUnavailable => firemage_mount_worker::FailureKind::SourceUnavailable,
                                    MountErrorCode::RestartRequired => firemage_mount_worker::FailureKind::RestartRequired,
                                    _ => firemage_mount_worker::FailureKind::ActionRequired,
                                },
                                reconnect: false, message: format!("{error:#}"),
                            };
                            if let Err(error) = runtime.record_mount_failure(work.id(), &row.id, &failure).await {
                                tracing::warn!(vm=%row.id, mount=work.id(), %error, "mount admission diagnostic could not be saved");
                            }
                            runtime.publish_mount_failure(&work, code).await;
                            entry.retry(code);
                        }
                    }
                }
            }
            _ = tick.tick() => {
                if !row.pid.zip(row.process_start.as_deref()).is_some_and(|(pid,start)| firemage_runtime_process::is_alive(pid,start)) {break;}
                for entry in entries.values_mut() {
                    if cancelled.is_cancelled() {break;}
                    if entry.work.cancelled.is_cancelled() && entry.outcome != Outcome::Failed(MountErrorCode::Removed) {
                        runtime.fence_mount_transfers(&row.id,Some(entry.work.id())).await?;
                        if let Some(active) = &entry.active {retire(active).await;}
                        runtime.publish_mount_failure(&entry.work,MountErrorCode::Removed).await;
                        entry.retry(MountErrorCode::Removed);
                    }
                    poll(&runtime, entry).await;
                    if !entry.work.cancelled.is_cancelled() && entry.is_retryable() && !entry.queued && entry.active.is_none() && Instant::now() >= entry.next {
                        if entry.work.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                            entry.retry(MountErrorCode::BindingUnavailable);
                        } else if setup.try_send(entry.work.clone()).is_ok() {entry.queued = true;}
                    }
                }
            }
        }
        states.send_replace(
            entries
                .iter()
                .map(|(id, entry)| (id.clone(), (entry.work.request.clone(), entry.outcome)))
                .collect(),
        );
    }
    Ok(())
    }.await;
    cancelled.cancel();
    drop(setup);
    let mut join_failure = None;
    for worker in workers {
        if let Err(error) = worker.await {
            join_failure.get_or_insert(error);
        }
    }
    // A setup result can own a newly admitted sync even when cancellation won the select.
    while let Ok((_work, result)) = admitted.try_recv() {
        if let Ok(active) = result {
            retire(&active).await;
        }
    }
    // The lifecycle owner fences streams before replacing this controller; late cleanup only
    // retires operation keys, so it cannot detach a replacement controller's healthy stream.
    for entry in entries.values() {
        if let Some(active) = &entry.active {
            retire(active).await;
        }
    }
    if let Some(error) = join_failure {
        return Err(error.into());
    }
    match &result {
        Ok(()) => tracing::debug!("mount supervisor stopped"),
        Err(error) => {
            tracing::error!(error = %format_args!("{error:#}"), "mount supervisor failed")
        }
    }
    result
}

fn finish_admission<'a>(
    entries: &'a mut BTreeMap<String, Entry>,
    work: &Work,
) -> Option<&'a mut Entry> {
    let entry = entries
        .get_mut(work.id())
        .filter(|entry| entry.work.is_same_binding(work))?;
    entry.work.reset_baseline &= work.reset_baseline;
    entry.queued = false;
    (entry.work.is_equal(work) && !entry.work.cancelled.is_cancelled()).then_some(entry)
}

#[cfg(test)]
mod tests;
