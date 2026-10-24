mod lane;

use super::prepared::PreparedBatch;
use firemage_mount_sync::OperationContext;
use lane::{Outcome, Work};
use std::{
    io,
    os::fd::AsRawFd,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

static HELPER_ACTIVE: AtomicBool = AtomicBool::new(false);

struct Permit<'a>(&'a AtomicBool);
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Admission<'a> {
    gate: &'a AtomicBool,
    #[cfg(test)]
    spawn_error: Option<(usize, i32)>,
}
impl<'a> Admission<'a> {
    fn new(gate: &'a AtomicBool) -> Self {
        Self {
            gate,
            #[cfg(test)]
            spawn_error: None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Serial,
    Concurrent { lanes: usize },
}

pub(super) fn prepared(
    batch: &PreparedBatch,
    context: Option<&OperationContext>,
    flush: &(dyn Fn(usize, i32) -> io::Result<()> + Sync),
    #[cfg(feature = "benchmark-faults")] timing: Option<&crate::benchmark_timing::Recorder>,
) -> io::Result<()> {
    prepared_with_admission(
        batch,
        context,
        flush,
        Admission::new(&HELPER_ACTIVE),
        #[cfg(feature = "benchmark-faults")]
        timing,
    )
    .map(|_| ())
}

fn prepared_with_admission(
    batch: &PreparedBatch,
    context: Option<&OperationContext>,
    flush: &(dyn Fn(usize, i32) -> io::Result<()> + Sync),
    admission: Admission<'_>,
    #[cfg(feature = "benchmark-faults")] timing: Option<&crate::benchmark_timing::Recorder>,
) -> io::Result<Mode> {
    run(
        batch.files.len(),
        Work {
            checkpoint: &|| context.map_or(Ok(()), OperationContext::checkpoint),
            flush: &|index| {
                let file = &batch.files[index];
                file.ensure_current(&batch.stage, context)?;
                let call = || flush(index, file.file.as_raw_fd());
                #[cfg(feature = "benchmark-faults")]
                let result = if let Some(timing) = timing {
                    timing.file_flush(call)
                } else {
                    call()
                };
                #[cfg(not(feature = "benchmark-faults"))]
                let result = call();
                let version = file.ensure_current(&batch.stage, context);
                result.and(version)
            },
        },
        admission,
        #[cfg(feature = "benchmark-faults")]
        timing,
    )
}

fn serial(count: usize, work: Work<'_>) -> io::Result<Mode> {
    lane::finish([lane::run(0..count, work, &AtomicBool::new(false))], count)?;
    (work.checkpoint)()?;
    Ok(Mode::Serial)
}

fn run(
    count: usize,
    work: Work<'_>,
    admission: Admission<'_>,
    #[cfg(feature = "benchmark-faults")] timing: Option<&crate::benchmark_timing::Recorder>,
) -> io::Result<Mode> {
    if count == 0 {
        return Err(io::Error::other("mount flush batch is empty"));
    }
    if count == 1 {
        #[cfg(feature = "benchmark-faults")]
        if let Some(timing) = timing {
            timing.select(crate::benchmark_timing::Selection::OneFile, 1);
        }
        return serial(count, work);
    }
    if admission
        .gate
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        #[cfg(feature = "benchmark-faults")]
        if let Some(timing) = timing {
            timing.select(crate::benchmark_timing::Selection::Busy, 1);
        }
        return serial(count, work);
    }
    // The permit outlives the entire scope, including joins during unwinding.
    let permit = Permit(admission.gate);
    let stop = AtomicBool::new(false);
    let lanes = count.min(4);
    let result = thread::scope(|scope| {
        let mut helpers = Vec::with_capacity(lanes - 1);
        let mut outcomes = Vec::with_capacity(lanes);
        let mut caller_end = count;
        let mut spawn_failed = false;
        for index in (1..lanes).rev() {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let start = count / lanes * index + (count % lanes).min(index);
            let range = start..caller_end;
            let stop = &stop;
            let spawn = || {
                thread::Builder::new()
                    .stack_size(256 * 1024)
                    .spawn_scoped(scope, move || lane::run(range, work, stop))
            };
            #[cfg(test)]
            let helper = match admission.spawn_error {
                Some((attempt, code)) if attempt == lanes - 1 - index => {
                    Err(io::Error::from_raw_os_error(code))
                }
                _ => spawn(),
            };
            #[cfg(not(test))]
            let helper = spawn();
            match helper {
                Ok(helper) => {
                    helpers.push((start, helper));
                    caller_end = start;
                }
                Err(_) => {
                    spawn_failed = true;
                    break;
                }
            }
        }
        let admitted = helpers.len() + 1;
        #[cfg(feature = "benchmark-faults")]
        if let Some(timing) = timing {
            timing.select(
                if spawn_failed {
                    crate::benchmark_timing::Selection::SpawnFailed
                } else {
                    crate::benchmark_timing::Selection::Concurrent
                },
                admitted,
            );
        }
        if helpers.is_empty() && spawn_failed {
            return None;
        }
        outcomes.push(lane::run(0..caller_end, work, &stop));
        for (start, helper) in helpers {
            outcomes.push(
                helper
                    .join()
                    .unwrap_or_else(|_| Outcome::panic(start, 0, &stop)),
            );
        }
        Some(lane::finish(outcomes, count).map(|()| admitted))
    });
    drop(permit);
    match result {
        None => serial(count, work),
        Some(result) => {
            let lanes = result?;
            (work.checkpoint)()?;
            Ok(Mode::Concurrent { lanes })
        }
    }
}

#[cfg(test)]
#[path = "../tests/concurrent_flush_tests.rs"]
mod tests;
