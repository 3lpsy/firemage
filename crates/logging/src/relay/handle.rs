use super::{
    reader::{Limiter, Line, classify, read_lines},
    vms::bound,
};
use crate::{filter::RELAY_TARGET, tail::Tail};
use std::{
    io::{self, Read},
    panic::{AssertUnwindSafe, catch_unwind},
    process::ExitStatus,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::watch;
use tracing::Level;

/// Relay threads only parse and dispatch lines; a small stack keeps many workers cheap.
const STACK: usize = 256 * 1024;
/// How long an exit report waits for the worker's last lines.
const EXIT_WAIT: Duration = Duration::from_millis(250);

/// Which worker a relayed line belongs to: `kind` (`mount`, `service`, `usbmuxd`, `usbfs`, ...)
/// and the id of the mount, service map or hardware generation it serves. `WorkerVms` ties
/// a label to the VMs whose logs its lines also reach.
#[derive(Clone, Debug)]
pub struct WorkerLabel {
    pub kind: &'static str,
    pub id: String,
}

/// Relays one worker's stderr into the parent's log on a dedicated thread, at the level each
/// line was logged at, and keeps the last lines for the exit report. Clones share the relay.
#[derive(Clone)]
pub struct StderrRelay {
    shared: Arc<Shared>,
    label: WorkerLabel,
}

struct Shared {
    state: Mutex<State>,
    done: Condvar,
    finished: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    tail: Tail,
    is_done: bool,
}

impl StderrRelay {
    pub(crate) fn spawn(
        source: impl Read + Send + 'static,
        label: WorkerLabel,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            done: Condvar::new(),
            finished: watch::Sender::new(false),
        });
        let thread = shared.clone();
        let relayed = label.clone();
        std::thread::Builder::new()
            .name(format!("relay-{}", label.kind))
            .stack_size(STACK)
            .spawn(move || {
                let mut source = source;
                let outcome =
                    catch_unwind(AssertUnwindSafe(|| relay(&mut source, &relayed, &thread)));
                if outcome.is_err() {
                    // Drain to EOF anyway: a closed pipe would fail or kill the worker's writes.
                    let _ = io::copy(&mut source, &mut io::sink());
                }
                thread.lock().is_done = true;
                thread.done.notify_all();
                thread.finished.send_replace(true);
            })?;
        Ok(Self { shared, label })
    }

    /// Logs the end of the worker: debug when the parent stopped it, otherwise its status and
    /// last stderr lines, at warn unless it exited cleanly.
    pub async fn report_exit(&self, status: Option<ExitStatus>, is_requested: bool) {
        let tail = self.finished(EXIT_WAIT).await;
        log_exit(&self.label, status, &tail, is_requested);
    }

    /// `report_exit` for synchronous owners; blocks up to 250 ms for the last lines.
    pub fn report_exit_blocking(&self, status: Option<ExitStatus>, is_requested: bool) {
        let tail = self.finish(EXIT_WAIT);
        log_exit(&self.label, status, &tail, is_requested);
    }

    /// The last lines read so far, scrubbed.
    pub fn tail(&self) -> Vec<String> {
        self.shared.lock().tail.lines()
    }

    /// Waits up to `wait` for the worker to close stderr, then returns the tail. Blocks: for
    /// synchronous exit paths only.
    pub fn finish(&self, wait: Duration) -> Vec<String> {
        let state = self.shared.lock();
        let (state, _) = self
            .shared
            .done
            .wait_timeout_while(state, wait, |state| !state.is_done)
            .unwrap_or_else(PoisonError::into_inner);
        state.tail.lines()
    }

    /// `finish` for async supervisors; never blocks a runtime thread.
    pub async fn finished(&self, wait: Duration) -> Vec<String> {
        let mut done = self.shared.finished.subscribe();
        let _ = tokio::time::timeout(wait, done.wait_for(|is_done| *is_done)).await;
        self.tail()
    }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn log_exit(label: &WorkerLabel, status: Option<ExitStatus>, tail: &[String], is_requested: bool) {
    let (kind, id) = (label.kind, label.id.as_str());
    let (vm, source) = routing(label);
    let (vm, log_source) = (vm.as_deref(), source);
    let described = status
        .as_ref()
        .map_or_else(|| "unknown".to_owned(), crate::describe_exit);
    if is_requested {
        tracing::debug!(worker = kind, id, vm, log_source, status = %described, "worker stopped");
    } else if status.is_some_and(|status| status.success()) {
        tracing::info!(worker = kind, id, vm, log_source, status = %described, "worker exited");
    } else {
        tracing::warn!(worker = kind, id, vm, log_source, status = %described, stderr_tail = ?tail, "worker exited");
    }
}

/// The `vm` list and `log_source` a bound worker's events carry; `None` records no field.
fn routing(label: &WorkerLabel) -> (Option<std::sync::Arc<str>>, Option<&'static str>) {
    bound(label).map_or((None, None), |bound| (Some(bound.vms), Some(bound.source)))
}

fn relay(source: impl Read, label: &WorkerLabel, shared: &Shared) {
    let mut limiter = Limiter::new(Instant::now());
    let mut previous = None;
    read_lines(source, |raw| {
        let Some(line) = classify(raw, previous) else {
            return;
        };
        previous = Some(line.level);
        shared.lock().tail.push(&firemage_redact::scrub(&line.text));
        if limiter.is_allowed(Instant::now(), line.text.len()) {
            report_dropped(label, &mut limiter);
            emit(label, &line);
        }
    });
    report_dropped(label, &mut limiter);
}

fn report_dropped(label: &WorkerLabel, limiter: &mut Limiter) {
    let dropped = limiter.take_dropped();
    if dropped > 0 {
        let (kind, id) = (label.kind, label.id.as_str());
        let (vm, log_source) = routing(label);
        let vm = vm.as_deref();
        tracing::warn!(target: RELAY_TARGET, worker = kind, id, vm, log_source, dropped, "worker log lines dropped");
    }
}

fn emit(label: &WorkerLabel, line: &Line) {
    let (kind, id, text) = (label.kind, label.id.as_str(), line.text.as_str());
    let (vm, log_source) = routing(label);
    let vm = vm.as_deref();
    match line.level {
        Level::ERROR => {
            tracing::error!(target: RELAY_TARGET, worker = kind, id, vm, log_source, "{text}")
        }
        Level::WARN => {
            tracing::warn!(target: RELAY_TARGET, worker = kind, id, vm, log_source, "{text}")
        }
        Level::INFO => {
            tracing::info!(target: RELAY_TARGET, worker = kind, id, vm, log_source, "{text}")
        }
        Level::DEBUG => {
            tracing::debug!(target: RELAY_TARGET, worker = kind, id, vm, log_source, "{text}")
        }
        _ => tracing::trace!(target: RELAY_TARGET, worker = kind, id, vm, log_source, "{text}"),
    }
}

#[cfg(test)]
mod tests;
