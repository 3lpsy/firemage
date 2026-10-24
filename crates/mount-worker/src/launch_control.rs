use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

/// Construction has no guest descriptors; cancellation fences its child before publication.
#[derive(Clone)]
pub struct LaunchControl {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}
impl LaunchControl {
    pub fn new(deadline: Instant) -> Self {
        Self {
            cancelled: Default::default(),
            deadline,
        }
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }
    pub(crate) fn ensure_active(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(io::Error::other("mount worker construction cancelled"));
        }
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "mount worker construction timed out",
            ));
        }
        Ok(())
    }
}
