use super::{
    budget::Budget,
    leader::Leader,
    owner::Owner,
    ring::Ring,
    timers::{CONSOLE_SETTLE, LINK_GRACE},
    tombstone::Tombstone,
};
use crate::session::process::ExitStatus;
use firemage_guest_protocol::{ServerMessage, SessionExit};
use std::{io, time::Instant};

/// How a session ends: hangup, sweep, retirement and failure.
impl Owner {
    /// Sends the hangup now; the sweep follows after the grace period. A registered leader is
    /// never hung up, so it never starts that clock either.
    pub(super) fn terminate(&mut self) {
        let leader = self.leader.as_ref();
        if let Some(leader) =
            leader.filter(|leader| !leader.is_registered() && self.hangup_at.is_none())
        {
            leader.hangup();
            self.hangup_at = Some(Instant::now());
        }
    }

    /// Kills whatever is left of a spawned session and reaps its leader. A registered leader
    /// is never killed; its link waits in `finishing` until the last output is delivered.
    pub(super) fn sweep(&mut self) {
        let reaped = match self.leader.take() {
            None => return,
            Some(Leader::Spawned(mut shell)) => shell.sweep(),
            Some(Leader::Registered(link)) => {
                let now = Instant::now();
                let since = self.exited.map_or(now, |(_, at)| at);
                if let Some(tee) = &mut self.tee {
                    let window = LINK_GRACE.saturating_sub(now.duration_since(since));
                    tee.favor_tail(&self.ring, window, now);
                }
                self.finishing = Some((link, since));
                None
            }
        };
        self.status = self.exited.map(|(status, _)| status).or(reaped);
        let status = *self.status.get_or_insert(ExitStatus {
            code: None,
            signal: Some(libc::SIGKILL),
        });
        self.exited.get_or_insert((status, Instant::now()));
    }

    /// Answers the main workload's `Done` once the attacher has its `Exit` and the console its
    /// copy, or `LINK_GRACE` after the exit, so a Job's reboot does not cut its last output.
    pub(super) fn settle_link(&mut self) {
        let is_delivered = self.current.is_none()
            && self
                .tee
                .as_ref()
                .is_none_or(|tee| tee.is_caught_up(&self.ring));
        let Some((link, _)) = self
            .finishing
            .take_if(|(_, since)| is_delivered || since.elapsed() >= LINK_GRACE)
        else {
            return;
        };
        // The drain that outlives the owner takes the tee's place and its budget.
        let (console, budget) = match self.tee.take() {
            Some(tee) => {
                tee.settle(CONSOLE_SETTLE);
                let (console, budget) = tee.into_parts();
                (Some(console), budget)
            }
            None => (None, Budget::new(Instant::now())),
        };
        link.finish(console, budget);
    }

    // After the sweep and delivery of the rest and `Exit`, retires the entry: a tombstone in its
    // place, or nothing. Returns false, adopting them, when attachments arrived meanwhile.
    pub(super) fn try_retire(&mut self) -> bool {
        let Some(status) = self.status else {
            return self.session.is_none() && self.current.is_none();
        };
        if self.current.is_some() || !self.closing.is_empty() || self.finishing.is_some() {
            return false;
        }
        let Some(session) = self.session.clone() else {
            return true;
        };
        // The main workload's tombstone stays for every later attach.
        let keep = session.is_main() || (!self.is_killed && !self.is_exit_delivered);
        let scrollback = self.registry.limits.scrollback;
        let ring = &mut self.ring;
        let modes = &self.modes;
        let pending = self.registry.retire(&session, || {
            keep.then(|| {
                // A tombstone keeps only what a replay can send.
                let mut ring = std::mem::replace(ring, Ring::new(0));
                ring.trim(scrollback);
                Tombstone {
                    info: session.info(Some(SessionExit {
                        code: status.code,
                        signal: status.signal,
                    })),
                    ring,
                    modes: modes.clone(),
                    since: Instant::now(),
                }
            })
        });
        let is_retired = pending.is_empty();
        self.adopt_newest(pending);
        is_retired
    }

    // A fatal error: the attacher hears about it and the session ends.
    pub(super) fn fail(&mut self, error: &io::Error) {
        let message = error.to_string();
        self.detach(Some(ServerMessage::Error { message }));
        self.sweep();
        // Without `Done`, `--main` drains the PTY to the console itself.
        self.finishing = None;
        let Some(session) = self.session.clone() else {
            return;
        };
        loop {
            let pending = self.registry.retire(&session, || None);
            if pending.is_empty() {
                return;
            }
            for attachment in pending {
                let message = "terminal session failed".into();
                drop(attachment.finish(Some(&ServerMessage::Error { message })));
            }
        }
    }
}
