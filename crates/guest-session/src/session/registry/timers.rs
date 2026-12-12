#![allow(unsafe_code)]
use super::{leader::Leader, owner::Owner, pump::READ};
use crate::session::{framing::MAX_PENDING, process::ExitStatus};
use firemage_guest_protocol::MAIN_DONE_WAIT;
use std::{
    io,
    time::{Duration, Instant},
};

const EXIT_SETTLE: Duration = Duration::from_millis(200);
const CLOSE_GRACE: Duration = Duration::from_secs(5);
/// How long after its exit the main workload's last output may take before `Done`, which then
/// waits up to `CONSOLE_SETTLE` for the console; together they stay under `MAIN_DONE_WAIT`.
pub(super) const LINK_GRACE: Duration = Duration::from_secs(3);
pub(super) const CONSOLE_SETTLE: Duration = Duration::from_secs(1);
const _: () =
    assert!(LINK_GRACE.as_millis() + CONSOLE_SETTLE.as_millis() + 500 < MAIN_DONE_WAIT.as_millis());
/// How often leader exit is checked on a kernel without pidfds.
const EXIT_TICK: Duration = Duration::from_millis(100);
/// Socket reads stop above this much pending PTY input; one read adds far less than the rest.
const INPUT_HIGH: usize = MAX_PENDING / 2;

impl Owner {
    /// While the attacher lags within one read of the ring's capacity, the PTY is left unread
    /// so the program blocks, as it would on a slow real terminal.
    pub(super) fn is_output_paused(&self) -> bool {
        self.current.as_ref().is_some_and(|current| {
            current.cursor.lag(&self.ring) as usize + READ > self.ring.capacity()
        })
    }

    /// While the program reads input slower than it arrives, the socket is left unread.
    pub(super) fn is_input_paused(&self) -> bool {
        self.input.len() > INPUT_HIGH
    }

    fn is_stalling(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|current| current.attachment.queued() > 0)
    }

    // A registered main workload never times out: only the lifecycle verbs end it.
    fn is_idle(&self) -> bool {
        self.session.is_some()
            && !self
                .leader
                .as_ref()
                .is_some_and(|leader| leader.is_registered())
            && self.current.is_none()
            && self.exited.is_none()
            && self.hangup_at.is_none()
    }

    /// The earliest time `check_exit` or `check_timers` has work; `None` blocks until an event.
    pub(super) fn deadline(&self) -> Option<Instant> {
        let limits = &self.registry.limits;
        let now = Instant::now();
        let leader = self.leader.as_ref();
        let exit_tick = leader
            .filter(|leader| self.exited.is_none() && leader.exit_fd().is_none())
            .map(|_| now + EXIT_TICK);
        let settle = self
            .exited
            .filter(|_| leader.is_some() && !self.is_output_paused())
            .map(|(_, at)| at + EXIT_SETTLE);
        let sweep = self
            .hangup_at
            .filter(|_| leader.is_some())
            .map(|at| at + limits.kill_grace);
        let timeout = limits
            .detached_timeout
            .filter(|_| self.is_idle())
            .map(|timeout| self.detached_at + timeout);
        let stall = self.is_stalling().then(|| self.progress + limits.stall);
        let closing = self
            .closing
            .iter()
            .map(|(_, since)| *since + CLOSE_GRACE)
            .min();
        let buffered = self
            .current
            .as_ref()
            .filter(|current| current.is_fresh)
            .map(|_| now);
        let link = self.link_since().map(|since| since + LINK_GRACE);
        let tee = self.tee.as_ref().and_then(|tee| tee.refill_at(&self.ring));
        [
            exit_tick,
            settle,
            sweep,
            timeout,
            stall,
            closing,
            buffered,
            link,
            tee,
            self.session.is_none().then_some(now + EXIT_TICK),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    // Former attachments get CLOSE_GRACE to take their last frame; then they are dropped.
    pub(super) fn drain_closing(&mut self) {
        self.closing.retain_mut(|(attachment, since)| {
            let is_flushing = attachment.flush().is_ok() && attachment.queued() > 0;
            is_flushing && since.elapsed() < CLOSE_GRACE
        });
    }

    /// After the loop, blocks until former attachments take their last frames or time out.
    pub(super) fn linger(&mut self) {
        while !self.closing.is_empty() {
            let mut poll: Vec<_> = self
                .closing
                .iter()
                .map(|(attachment, _)| libc::pollfd {
                    fd: attachment.fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                })
                .collect();
            unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as _, 100) };
            self.drain_closing();
        }
    }

    // When the main workload's `LINK_GRACE` started: its exit, while it is being delivered.
    fn link_since(&self) -> Option<Instant> {
        let is_registered = self.leader.as_ref().is_some_and(Leader::is_registered);
        let exited = self.exited.filter(|_| is_registered).map(|(_, at)| at);
        exited.or(self.finishing.as_ref().map(|(_, since)| *since))
    }

    /// Keeps the exited leader unreaped briefly so its last output drains, then sweeps. The main
    /// workload is swept by `LINK_GRACE` even while a lagging attacher pauses the drain.
    pub(super) fn check_exit(&mut self) -> io::Result<()> {
        let Some(leader) = &mut self.leader else {
            return Ok(());
        };
        if self.exited.is_none()
            && let Some(status) = leader.exit_status()?
        {
            self.exited = Some((status, Instant::now()));
        }
        // Settled once the PTY is drained; paused output defers it, and the stall rule bounds that.
        let is_due =
            |(_, at): (ExitStatus, Instant)| self.pty_closed || at.elapsed() >= EXIT_SETTLE;
        let is_overdue = self
            .link_since()
            .is_some_and(|since| since.elapsed() >= LINK_GRACE);
        if self.exited.is_some_and(is_due) && (self.is_master_drained() || is_overdue) {
            self.sweep();
        }
        Ok(())
    }

    pub(super) fn check_timers(&mut self) -> io::Result<()> {
        if !self.registry.is_enabled()
            && !self
                .session
                .as_ref()
                .is_some_and(|session| session.is_main())
            && self.hangup_at.is_none()
        {
            self.terminate();
        }
        let registry = self.registry.clone();
        let limits = &registry.limits;
        if self
            .hangup_at
            .is_some_and(|at| at.elapsed() >= limits.kill_grace)
        {
            self.sweep();
        }
        if self.is_idle()
            && let Some(timeout) = limits.detached_timeout
            && self.detached_at.elapsed() >= timeout
        {
            self.terminate();
        }
        if self.is_stalling() && self.progress.elapsed() >= limits.stall {
            return self.lost();
        }
        Ok(())
    }
}
