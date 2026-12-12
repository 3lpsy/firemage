#![allow(unsafe_code)]
use super::{attachment::WINDOW, leader::Leader, owner::Owner, replay::Lost};
use crate::session::{
    framing,
    pty::{self, Chunk},
};
use firemage_guest_protocol::{MAX_DATA_BYTES, ServerMessage, encode_data};
use std::{io, os::fd::AsRawFd, time::Instant};

/// Largest PTY read; output is paused while one more read could push the attacher off the ring.
pub(super) const READ: usize = 8192;
/// Most bytes an exit drain reads; more means another process is still writing.
const DRAIN_BUDGET: u64 = 256 * 1024;

pub(super) struct Events {
    pub master: libc::c_short,
    pub socket: libc::c_short,
}

impl Owner {
    /// Queues ring output up to the window, then `Exit` once the swept session is caught up.
    /// A failed write drops only the attacher of a named session.
    pub(super) fn feed(&mut self) -> io::Result<()> {
        match self.queue_output() {
            Ok(false) => Ok(()),
            Ok(true) => self.lost(),
            Err(error) => self.attachment_failed(error),
        }
    }

    // Returns whether the attacher fell behind the ring.
    fn queue_output(&mut self) -> io::Result<bool> {
        let Some(current) = &mut self.current else {
            return Ok(false);
        };
        let mut is_lost = false;
        // Refill whenever the socket took the whole queue: a paused PTY will not wake the loop.
        loop {
            // The stall clock counts from when output starts waiting, not from an idle spell.
            if current.attachment.queued() == 0 {
                self.progress = Instant::now();
            }
            while current.attachment.queued() < WINDOW {
                match current.cursor.next(&self.ring, MAX_DATA_BYTES) {
                    Ok(Some(chunk)) => current.attachment.send(&ServerMessage::Output {
                        data: encode_data(&chunk),
                    })?,
                    Ok(None) => break,
                    Err(Lost) => {
                        is_lost = true;
                        break;
                    }
                }
            }
            if let Some(status) = self.status
                && !current.is_exit_sent
                && current.cursor.is_caught_up(&self.ring)
            {
                current.attachment.send(&ServerMessage::Exit {
                    code: status.code,
                    signal: status.signal,
                })?;
                current.is_exit_sent = true;
            }
            if current.attachment.flush()? {
                self.progress = Instant::now();
            }
            let is_more = current.attachment.queued() == 0
                && !is_lost
                && !current.cursor.is_caught_up(&self.ring);
            if !is_more {
                break;
            }
        }
        if current.is_exit_sent && current.attachment.queued() == 0 {
            self.is_exit_delivered = true;
            self.detach(None);
        }
        Ok(is_lost)
    }

    /// Waits for the PTY, the wakeup, the attachment or the next deadline. The PTY is not read
    /// while output is paused and the socket is not read while input is paused, though a hangup
    /// still shows.
    pub(super) fn poll(&mut self) -> io::Result<Events> {
        let timeout = self.deadline().map_or(-1, |at| {
            let wait = at.saturating_duration_since(Instant::now());
            wait.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32
        });
        let leader = self.leader.as_ref();
        let master = leader.filter(|_| !self.pty_closed).map(|leader| {
            let read = if self.is_output_paused() {
                0
            } else {
                libc::POLLIN
            };
            let write = if self.input.is_empty() {
                0
            } else {
                libc::POLLOUT
            };
            (leader.master().as_raw_fd(), read | write)
        });
        let socket = self.current.as_ref().map(|current| {
            let read = if self.is_input_paused() {
                libc::POLLRDHUP
            } else {
                libc::POLLIN
            };
            let write = if current.attachment.queued() > 0 {
                libc::POLLOUT
            } else {
                0
            };
            (current.attachment.fd(), read | write)
        });
        let exit = leader
            .filter(|_| self.exited.is_none())
            .and_then(Leader::exit_fd)
            .map(|fd| (fd, libc::POLLIN));
        let tee = self
            .tee
            .as_ref()
            .filter(|tee| tee.is_writable(&self.ring))
            .map(|tee| (tee.fd(), libc::POLLOUT));
        let wake = self
            .session
            .as_ref()
            .map(|session| (session.wake_fd(), libc::POLLIN));
        let mut poll: Vec<_> = [wake, master, socket, exit, tee]
            .into_iter()
            .map(pollfd)
            .collect();
        poll.extend(
            self.closing
                .iter()
                .map(|(attachment, _)| pollfd(Some((attachment.fd(), libc::POLLOUT)))),
        );
        if unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as _, timeout) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        self.drain_closing();
        Ok(Events {
            master: poll[1].revents,
            socket: poll[2].revents,
        })
    }

    /// New attachments take over; only the newest of a batch stays. A kill hangs the session up.
    pub(super) fn on_wake(&mut self) {
        let Some(session) = self.session.clone() else {
            return;
        };
        session.drain_wake();
        let (pending, is_kill) = {
            let mut shared = session.shared();
            (
                std::mem::take(&mut shared.pending),
                std::mem::take(&mut shared.kill),
            )
        };
        self.adopt_newest(pending);
        if is_kill {
            self.is_killed = true;
            self.terminate();
        }
    }

    pub(super) fn on_master(&mut self, events: libc::c_short) {
        // An attachment adopted since the poll may have moved the pause point.
        let is_paused = self.is_output_paused();
        // Every slave is closed, so pending input can never be taken; stop polling for it.
        if is_paused && events & libc::POLLHUP != 0 {
            self.input.clear();
            return;
        }
        if !is_paused && events & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            self.read_master();
        }
        let Some(leader) = self.leader.as_mut() else {
            return;
        };
        if events & libc::POLLOUT != 0
            && framing::flush(leader.master_mut(), &mut self.input).is_err()
        {
            self.input.clear();
        }
    }

    /// Reads the PTY until it would block or closes, stopping early if output pauses. `true`
    /// once nothing more is waiting, or after `DRAIN_BUDGET` bytes from a program still writing.
    pub(super) fn is_master_drained(&mut self) -> bool {
        let start = self.ring.end();
        while !self.pty_closed && self.ring.end() - start < DRAIN_BUDGET {
            if self.is_output_paused() {
                return false;
            }
            if !self.read_master() {
                return true;
            }
        }
        true
    }

    // One PTY read into the ring; `false` when nothing was read.
    fn read_master(&mut self) -> bool {
        let Some(leader) = self.leader.as_mut() else {
            return false;
        };
        let mut buffer = [0; READ];
        match pty::read_chunk(leader.master_mut(), &mut buffer) {
            Chunk::Data(count) => {
                self.modes.scan(self.ring.end(), &buffer[..count]);
                self.ring.push(&buffer[..count]);
                true
            }
            Chunk::Idle => false,
            Chunk::Closed => {
                self.close_pty();
                false
            }
        }
    }

    // No slave is left to take pending input, and a full input queue would pause the socket.
    fn close_pty(&mut self) {
        self.pty_closed = true;
        self.input.clear();
    }
}

fn pollfd(target: Option<(i32, libc::c_short)>) -> libc::pollfd {
    let (fd, events) = target.filter(|(_, events)| *events != 0).unwrap_or((-1, 0));
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}
