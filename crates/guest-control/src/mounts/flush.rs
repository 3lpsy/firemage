use super::registry::Registry;
use crate::mount_run::{FlushRequest, RunControl};
use firemage_guest_workload::STATE;
use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct Flush(Mutex<Stage>);

#[derive(Default)]
struct Stage {
    requested: Option<(String, String)>,
    committed: Option<(String, String)>,
}

impl Flush {
    pub(crate) fn adopt(&self, run: &str) {
        let mut stage = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if stage
            .requested
            .as_ref()
            .is_some_and(|(previous, _)| previous != run)
        {
            *stage = Stage::default();
        }
    }
    pub(super) fn request(&self, run: &str, token: &str) {
        let mut stage = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let request = (run.into(), token.into());
        if stage.requested.as_ref() != Some(&request) {
            stage.requested = Some(request);
            stage.committed = None;
        }
    }
    pub(super) fn capture(&self, run: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .requested
            .as_ref()
            .filter(|(requested_run, _)| requested_run == run)
            .map(|(_, token)| token.clone())
    }
    pub(super) fn is_forcing_sync(&self) -> bool {
        let stage = self.0.lock().unwrap_or_else(|error| error.into_inner());
        stage.requested.is_some() && stage.requested != stage.committed
    }
    pub(super) fn committed(&self, run: &str, token: Option<&str>) {
        let Some(token) = token else {
            return;
        };
        let mut stage = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if stage
            .requested
            .as_ref()
            .is_some_and(|(requested_run, requested_token)| {
                requested_run == run && requested_token == token
            })
        {
            stage.committed = stage.requested.clone();
        }
    }
    pub(super) fn is_done(&self, run: &str, token: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .committed
            .as_ref()
            .is_some_and(|(requested_run, requested_token)| {
                requested_run == run && requested_token == token
            })
    }
}

/// Only matching post-settlement reports acknowledge every required outbound binding.
pub(crate) fn watch(registry: Arc<Registry>) {
    std::thread::spawn(move || {
        let mut prepared = None;
        let mut started = Instant::now();
        let mut last_report = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let Some(run) = registry.run.get() else {
                continue;
            };
            let Ok(Some(request)) = run.read_flush(false) else {
                continue;
            };
            let key = (request.run_token.clone(), request.token.clone());
            if prepared.as_ref() != Some(&key) {
                if let Err(error) = run
                    .suspend(&request.run_token, &request.run_token)
                    .and_then(|()| super::control::freeze(true))
                {
                    if last_report.elapsed() >= Duration::from_secs(5) {
                        eprintln!(
                            "[firemage] final mount synchronization waiting to freeze workload: {error}"
                        );
                        last_report = Instant::now();
                    }
                    continue;
                }
                prepared = Some(key);
                started = Instant::now();
                last_report = started;
                eprintln!(
                    "[firemage] final mount synchronization waiting for {} outbound mounts",
                    request.bindings.len()
                );
            }
            let bindings = registry
                .bindings()
                .into_iter()
                .map(|binding| (binding.definition.attachment.mount_id.clone(), binding))
                .collect();
            let result = run.advance_flush(|request| {
                let complete = is_complete(&bindings, request);
                if !complete && last_report.elapsed() >= Duration::from_secs(5) {
                    let pending: Vec<_> = request.bindings.iter().filter_map(|(id, generation)| {
                        let ready = bindings.get(id).is_some_and(|binding|
                            binding.generation == *generation
                                && binding.active.load(std::sync::atomic::Ordering::Acquire)
                                && binding.flush.is_done(&request.run_token, &request.token));
                        (!ready).then_some(id.as_str())
                    }).collect();
                    eprintln!("[firemage] final mount synchronization waiting: elapsed_s={} pending={}/{} mounts={:?}",
                        started.elapsed().as_secs(), pending.len(), request.bindings.len(), &pending[..pending.len().min(8)]);
                    last_report = Instant::now();
                }
                complete
            });
            if let Err(error) = result
                && last_report.elapsed() >= Duration::from_secs(5)
            {
                eprintln!(
                    "[firemage] final mount synchronization could not acknowledge progress: {error}"
                );
                last_report = Instant::now();
            }
        }
    });
}

fn is_complete(
    bindings: &BTreeMap<String, Arc<super::registry::Binding>>,
    request: &FlushRequest,
) -> bool {
    let mut complete = true;
    for (id, generation) in &request.bindings {
        let Some(binding) = bindings.get(id) else {
            complete = false;
            continue;
        };
        if binding.generation != *generation
            || !binding.active.load(std::sync::atomic::Ordering::Acquire)
        {
            complete = false;
            continue;
        }
        binding.flush.request(&request.run_token, &request.token);
        complete &= binding.flush.is_done(&request.run_token, &request.token);
    }
    complete
}

/// The root-only workload helper requests a bounded final pass against an exact run and set.
pub fn request() -> io::Result<()> {
    firemage_guest_workload::ensure_root()?;
    let run = RunControl::open(
        firemage_guest_workload::directory(STATE, true)?,
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .into(),
        crate::mount_progress::ProgressView::new()?,
    )?;
    let request = run.request_flush()?;
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if let Some(completed) = run.read_flush(true)?
            && completed.run_token == request.run_token
            && completed.token == request.token
            && run.read_flush(false)?.as_ref() == Some(&completed)
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "final mount synchronization did not finish within 120 seconds; inspect pending mounts in the guest serial log",
    ))
}

#[cfg(test)]
mod tests;
