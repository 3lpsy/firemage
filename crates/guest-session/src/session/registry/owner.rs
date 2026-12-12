use super::{
    attachment::Attachment,
    leader::{Leader, MainLink},
    replay::Cursor,
    ring::Ring,
    session::Session,
    table::{EphemeralSlot, Registry},
    tee::Tee,
};
use crate::session::process::ExitStatus;
use firemage_guest_protocol::{DetachReason, ServerMessage, TerminalModes};
use std::{io, sync::Arc, time::Instant};

const MAX_CLOSING: usize = 4;

pub(super) struct Current {
    pub(super) attachment: Attachment,
    pub(super) cursor: Cursor,
    pub(super) is_exit_sent: bool,
    /// Bytes read past the opening frame are still unparsed.
    pub(super) is_fresh: bool,
}

/// Runs one session: reads the PTY into the ring, feeds the current attachment from it, and
/// outlives attachments when the session is named. Also the one loop for ephemeral sessions.
pub(super) struct Owner {
    pub(super) registry: Arc<Registry>,
    /// `None` for an ephemeral session, which ends with its attachment.
    pub(super) session: Option<Arc<Session>>,
    slot: Option<EphemeralSlot>,
    /// Taken at the sweep; a registered leader then waits in `finishing`.
    pub(super) leader: Option<Leader>,
    /// The main workload's copy to the serial console.
    pub(super) tee: Option<Tee>,
    /// The swept main link, answered with `Done` once the last output is delivered.
    pub(super) finishing: Option<(MainLink, Instant)>,
    pub(super) ring: Ring,
    pub(super) modes: TerminalModes,
    pub(super) current: Option<Current>,
    /// Former attachments still sending their last frame, with when they were detached.
    pub(super) closing: Vec<(Attachment, Instant)>,
    pub(super) input: Vec<u8>,
    /// The leader's status as first seen, before the sweep.
    pub(super) exited: Option<(ExitStatus, Instant)>,
    /// Set once the session is swept; the owner then only delivers what is left.
    pub(super) status: Option<ExitStatus>,
    pub(super) is_exit_delivered: bool,
    pub(super) pty_closed: bool,
    pub(super) detached_at: Instant,
    pub(super) hangup_at: Option<Instant>,
    pub(super) is_killed: bool,
    pub(super) progress: Instant,
}

impl Owner {
    pub(super) fn new(
        registry: Arc<Registry>,
        session: Option<Arc<Session>>,
        slot: Option<EphemeralSlot>,
        leader: Leader,
        capacity: usize,
    ) -> Self {
        Self {
            registry,
            session,
            slot,
            leader: Some(leader),
            tee: None,
            finishing: None,
            ring: Ring::new(capacity),
            modes: TerminalModes::default(),
            current: None,
            closing: Vec::new(),
            input: Vec::new(),
            exited: None,
            status: None,
            is_exit_delivered: false,
            pty_closed: false,
            detached_at: Instant::now(),
            hangup_at: None,
            is_killed: false,
            progress: Instant::now(),
        }
    }

    pub(super) fn run(mut self) -> io::Result<()> {
        loop {
            let result = self.step();
            match result {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(error) => {
                    self.fail(&error);
                    // Frees the slot now; the attacher still gets its last frames.
                    self.slot = None;
                    self.linger();
                    return Err(error);
                }
            }
        }
    }

    // One loop iteration; `true` once nothing is left to do.
    fn step(&mut self) -> io::Result<bool> {
        self.feed()?;
        if let Some(tee) = &mut self.tee {
            tee.feed(&self.ring, Instant::now());
        }
        self.settle_link();
        if self.try_retire() {
            return Ok(true);
        }
        let events = self.poll()?;
        self.on_wake();
        self.on_master(events.master);
        self.on_socket(events.socket)?;
        self.check_exit()?;
        self.check_timers()?;
        Ok(false)
    }

    /// Adopts the newest of `pending`. Each older one gets its greeting, then `TakenOver`, so
    /// every client sees `Attached` before `Detached`.
    pub(super) fn adopt_newest(&mut self, mut pending: Vec<Attachment>) {
        let newest = pending.pop();
        for mut attachment in pending {
            let greeting = attachment.greeting.clone();
            let taken = ServerMessage::Detached {
                reason: DetachReason::TakenOver,
            };
            if attachment.send(&greeting).is_ok() && attachment.send(&taken).is_ok() {
                let _ = attachment.flush();
                self.park(attachment);
            }
        }
        if let Some(attachment) = newest {
            self.adopt(attachment);
        }
    }

    /// Makes `attachment` current: greeting, replay plan, size and a forced redraw.
    pub(super) fn adopt(&mut self, mut attachment: Attachment) {
        self.detach(Some(ServerMessage::Detached {
            reason: DetachReason::TakenOver,
        }));
        let greeting = attachment.greeting.clone();
        if attachment.send(&greeting).is_err() {
            return;
        }
        let is_running = self.exited.is_none();
        let cursor = match self.session {
            None => Cursor::live(self.ring.end()),
            Some(_) => {
                let scrollback = self.registry.limits.scrollback;
                Cursor::replay(&self.ring, &self.modes, scrollback, is_running)
            }
        };
        if let Some(leader) = self.leader.as_ref().filter(|_| is_running)
            && !attachment.is_created()
        {
            let (rows, cols) = attachment.size;
            let _ = leader.resize(rows, cols);
            let _ = leader.signal_foreground(libc::SIGWINCH);
        }
        if let Some(session) = &self.session {
            let mut shared = session.shared();
            shared.attached = true;
            shared.size = attachment.size;
        }
        self.progress = Instant::now();
        self.current = Some(Current {
            attachment,
            cursor,
            is_exit_sent: false,
            is_fresh: true,
        });
    }

    /// Unplugs the current attachment, if any; pending input from it is dropped.
    pub(super) fn detach(&mut self, last: Option<ServerMessage>) {
        if let Some(current) = self.current.take() {
            if let Some(rest) = current.attachment.finish(last.as_ref()) {
                self.park(rest);
            }
            self.detached_at = Instant::now();
        }
        self.input.clear();
        if let Some(session) = &self.session {
            session.shared().attached = false;
        }
    }

    // Keeps a former attachment until its last frames leave or CLOSE_GRACE passes.
    fn park(&mut self, attachment: Attachment) {
        if attachment.queued() == 0 {
            return;
        }
        if self.closing.len() >= MAX_CLOSING {
            self.closing.remove(0);
        }
        self.closing.push((attachment, Instant::now()));
    }
}
