use firemage_mount_sync::work_interruption_kind;
use std::{
    io,
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy)]
pub(super) struct Work<'a> {
    pub checkpoint: &'a (dyn Fn() -> io::Result<()> + Sync),
    pub flush: &'a (dyn Fn(usize) -> io::Result<()> + Sync),
}

enum State {
    Complete,
    PeerStopped,
    Failed { index: usize, error: io::Error },
}
pub(super) struct Outcome {
    completed: usize,
    state: State,
}
impl Outcome {
    fn failed(index: usize, completed: usize, error: io::Error, stop: &AtomicBool) -> Self {
        stop.store(true, Ordering::Release);
        Self {
            completed,
            state: State::Failed { index, error },
        }
    }
    pub(super) fn panic(index: usize, completed: usize, stop: &AtomicBool) -> Self {
        Self::failed(
            index,
            completed,
            io::Error::other("mount batch flush panicked"),
            stop,
        )
    }
}

pub(super) fn run(range: Range<usize>, work: Work<'_>, stop: &AtomicBool) -> Outcome {
    let mut completed = 0;
    let mut current = range.start;
    let result = catch_unwind(AssertUnwindSafe(|| {
        for index in range {
            current = index;
            if stop.load(Ordering::Acquire) {
                return Outcome {
                    completed,
                    state: State::PeerStopped,
                };
            }
            if let Err(error) = (work.checkpoint)().and_then(|()| (work.flush)(index)) {
                return Outcome::failed(index, completed, error, stop);
            }
            completed += 1;
            if let Err(error) = (work.checkpoint)() {
                return Outcome::failed(index, completed, error, stop);
            }
        }
        Outcome {
            completed,
            state: State::Complete,
        }
    }));
    result.unwrap_or_else(|_| Outcome::panic(current, completed, stop))
}

pub(super) fn finish(outcomes: impl IntoIterator<Item = Outcome>, count: usize) -> io::Result<()> {
    let mut completed = 0;
    let mut all_complete = true;
    let mut failure: Option<((bool, usize), io::Error)> = None;
    for outcome in outcomes {
        completed += outcome.completed;
        match outcome.state {
            State::Complete => (),
            State::PeerStopped => all_complete = false,
            State::Failed { index, error } => {
                all_complete = false;
                let rank = (work_interruption_kind(&error).is_some(), index);
                if failure
                    .as_ref()
                    .is_none_or(|(previous, _)| rank < *previous)
                {
                    failure = Some((rank, error));
                }
            }
        }
    }
    if let Some((_, error)) = failure {
        return Err(error);
    }
    if !all_complete || completed != count {
        return Err(io::Error::other(
            "mount batch flush did not complete every file",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/flush_lane_tests.rs"]
mod tests;
