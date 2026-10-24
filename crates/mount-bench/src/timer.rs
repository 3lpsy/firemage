use firemage_mount_sync::OperationContext;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Instant,
};

pub struct Timer {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}
impl Timer {
    pub fn start(
        context: OperationContext,
        cancel: Option<u64>,
        yield_after: Option<u64>,
        revoke: Option<u64>,
        source: Option<Arc<AtomicBool>>,
        timeout_ms: u64,
    ) -> io::Result<Self> {
        let mut events = Vec::new();
        for (time, action) in [(cancel, 0), (yield_after, 1), (revoke, 2)] {
            if let Some(ms) = time {
                events.push((crate::command::duration(ms)?, action));
            }
        }
        if source.is_some() {
            events.push((crate::command::duration(timeout_ms)?, 0));
        }
        if events.is_empty() {
            return Ok(Self {
                stop: None,
                thread: None,
            });
        }
        events.sort_by_key(|event| event.0);
        let (stop, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let start = Instant::now();
            for (after, action) in events {
                if !matches!(
                    receiver.recv_timeout(after.saturating_sub(start.elapsed())),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return;
                }
                if action == 1 {
                    context.request_yield();
                } else {
                    if let Some(source) = &source {
                        source.store(true, Ordering::Release);
                    }
                    if action == 0 {
                        context.cancel();
                    }
                }
            }
        });
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(stop) = &self.stop {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn deadline(ms: u64) -> io::Result<Instant> {
    Instant::now()
        .checked_add(crate::command::duration(ms)?)
        .ok_or_else(|| io::Error::other("benchmark deadline overflow"))
}
