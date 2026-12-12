#![allow(unsafe_code)]
use super::{
    budget::{BURST, Budget},
    ring::Ring,
};
use std::{
    fs::File,
    io::{self, Write},
    os::fd::{AsRawFd, RawFd},
    time::{Duration, Instant},
};

const NOTICE: &[u8] = b"\r\n[firemage] serial output truncated\r\n";
const CHUNK: usize = 16_384;
/// What `favor_tail` keeps: half a burst, so a console slower than the budget still takes it
/// in time (a UART costs a VM exit per byte).
const TAIL: u64 = BURST as u64 / 2;

/// Copies a session's ring to the serial console without ever pausing the PTY, within the
/// serial `Budget`. A copy that falls off the ring skips to the newest output and notes the gap
/// once.
pub struct Tee {
    console: File,
    offset: u64,
    pending: Vec<u8>,
    is_broken: bool,
    budget: Budget,
}

impl Tee {
    /// `console` is the helper's own non-blocking description, never the inherited stdout.
    pub fn new(console: File, now: Instant) -> Self {
        Self {
            console,
            offset: 0,
            pending: Vec::new(),
            is_broken: false,
            budget: Budget::new(now),
        }
    }

    /// Whether a console write may go out now; otherwise `refill_at` says when.
    pub fn is_writable(&self, ring: &Ring) -> bool {
        !self.is_caught_up(ring) && self.budget.ready_at().is_none()
    }

    /// When a lagging copy may write again.
    pub fn refill_at(&self, ring: &Ring) -> Option<Instant> {
        self.budget.ready_at().filter(|_| !self.is_caught_up(ring))
    }

    pub fn fd(&self) -> RawFd {
        self.console.as_raw_fd()
    }

    pub fn is_caught_up(&self, ring: &Ring) -> bool {
        self.is_broken || (self.pending.is_empty() && self.offset >= ring.end())
    }

    /// Writes what the console takes at `now` within the budget; a console error ends the copy.
    pub fn feed(&mut self, ring: &Ring, now: Instant) {
        if self.is_broken {
            return;
        }
        if self.offset < ring.start() {
            self.offset = ring.end();
            self.pending = NOTICE.to_vec();
        }
        // Refilled once per feed, so a spent budget is not trickled out byte by byte.
        let mut left = self.budget.available(now);
        loop {
            let allowed = CHUNK.min(left);
            if allowed == 0 {
                return;
            }
            let is_pending = !self.pending.is_empty();
            let bytes = if is_pending {
                &self.pending[..self.pending.len().min(allowed)]
            } else {
                match ring.read(self.offset, allowed) {
                    Some(chunk) if !chunk.is_empty() => chunk,
                    _ => return,
                }
            };
            let count = match self.console.write(bytes) {
                Ok(0) => return,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
                Err(_) => {
                    self.is_broken = true;
                    return;
                }
            };
            self.budget.spend(count);
            left -= count;
            if is_pending {
                self.pending.drain(..count);
            } else {
                self.offset += count as u64;
            }
        }
    }

    /// Once the program is gone its last lines matter most: a copy that cannot finish within
    /// `window` skips to the newest `TAIL` bytes at a line start, with the notice, on a full budget.
    pub fn favor_tail(&mut self, ring: &Ring, window: Duration, now: Instant) {
        let lag = ring.end().saturating_sub(self.offset) + self.pending.len() as u64;
        if self.is_broken || lag <= self.budget.within(window, now) {
            return;
        }
        // Never step back over bytes the console already has.
        let from = ring
            .end()
            .saturating_sub(TAIL)
            .max(ring.start())
            .max(self.offset);
        self.budget.fill(now);
        if from == self.offset {
            return;
        }
        let line = ring.line_start(from);
        self.offset = if line < ring.end() { line } else { from };
        self.pending = NOTICE.to_vec();
    }

    /// Waits up to `limit` for the console to transmit its queue, before the guest may reboot.
    pub fn settle(&self, limit: Duration) {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            let mut queued: libc::c_int = 0;
            if unsafe { libc::ioctl(self.fd(), libc::TIOCOUTQ as _, &mut queued) } < 0
                || queued <= 0
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The console and the budget, for the drain that outlives the owner.
    pub fn into_parts(self) -> (File, Budget) {
        (self.console, self.budget)
    }
}
