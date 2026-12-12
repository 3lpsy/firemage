#![allow(unsafe_code)]
use super::super::framing;
use firemage_guest_protocol::{ClientMessage, ServerMessage, write_frame};
use std::{
    collections::VecDeque,
    fs::File,
    io,
    os::fd::{AsRawFd, RawFd},
    time::{Duration, Instant},
};

/// Output queued past this is left in the ring until the client drains it.
pub const WINDOW: usize = 65_536;
const STALL: Duration = Duration::from_secs(10);

/// One client connection to a session: the socket, partial input and queued frames. After
/// handover it belongs to the session's owner thread, not to a connection thread.
pub struct Attachment {
    socket: File,
    incoming: Vec<u8>,
    outgoing: Vec<u8>,
    /// Lengths of the frames in `outgoing`; the first may be partly written.
    frames: VecDeque<usize>,
    is_partial: bool,
    pub size: (u16, u16),
    /// First frame the owner sends: `Ready` or `Attached`.
    pub greeting: ServerMessage,
}

impl Attachment {
    /// `incoming` holds bytes read past the opening frame.
    pub fn new(socket: File, incoming: Vec<u8>) -> io::Result<Self> {
        framing::nonblocking(&socket)?;
        Ok(Self {
            socket,
            incoming,
            outgoing: Vec::new(),
            frames: VecDeque::new(),
            is_partial: false,
            size: (24, 80),
            greeting: ServerMessage::Ready,
        })
    }

    pub fn fd(&self) -> RawFd {
        self.socket.as_raw_fd()
    }

    pub fn is_created(&self) -> bool {
        matches!(
            self.greeting,
            ServerMessage::Ready | ServerMessage::Attached { created: true, .. }
        )
    }

    pub fn queued(&self) -> usize {
        self.outgoing.len()
    }

    pub fn send(&mut self, message: &ServerMessage) -> io::Result<()> {
        let before = self.outgoing.len();
        write_frame(&mut self.outgoing, message)?;
        self.frames.push_back(self.outgoing.len() - before);
        Ok(())
    }

    /// One non-blocking write; returns whether any byte left the queue.
    pub fn flush(&mut self) -> io::Result<bool> {
        let before = self.outgoing.len();
        framing::flush(&mut self.socket, &mut self.outgoing)?;
        let mut written = before - self.outgoing.len();
        while written > 0 {
            let front = self
                .frames
                .front_mut()
                .ok_or_else(|| io::Error::other("queued bytes have no frame"))?;
            if *front <= written {
                written -= *front;
                self.frames.pop_front();
                self.is_partial = false;
            } else {
                *front -= written;
                written = 0;
                self.is_partial = true;
            }
        }
        Ok(before != self.outgoing.len())
    }

    /// Blocks until at most `target` bytes are queued; fails after 10 s without progress.
    pub fn drain(&mut self, target: usize) -> io::Result<()> {
        let mut progress = Instant::now();
        while self.outgoing.len() > target {
            let mut poll = libc::pollfd {
                fd: self.fd(),
                events: libc::POLLOUT,
                revents: 0,
            };
            unsafe { libc::poll(&mut poll, 1, 100) };
            if self.flush()? {
                progress = Instant::now();
            } else if progress.elapsed() > STALL {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "terminal client is too slow",
                ));
            }
        }
        Ok(())
    }

    /// Reads what is available; `false` on end of stream.
    pub fn receive(&mut self) -> io::Result<bool> {
        framing::receive(&mut self.socket, &mut self.incoming)
    }

    pub fn next_message(&mut self) -> io::Result<Option<ClientMessage>> {
        framing::next_message(&mut self.incoming)
    }

    /// Sends `message` and waits for it to leave, for single-reply connections.
    pub fn reply(mut self, message: &ServerMessage) -> io::Result<()> {
        self.send(message)?;
        self.drain(0)
    }

    /// Completes a partly written frame, drops the rest of the queue and queues `last`. Returns
    /// the attachment while bytes remain, for the caller to drain or drop; delivery is best
    /// effort, since a half-open peer may never read them.
    #[must_use]
    pub fn finish(mut self, last: Option<&ServerMessage>) -> Option<Self> {
        let keep = if self.is_partial {
            self.frames.front().copied().unwrap_or(0)
        } else {
            0
        };
        self.outgoing.truncate(keep);
        self.frames.retain(|_| false);
        if keep > 0 {
            self.frames.push_back(keep);
        }
        if let Some(message) = last {
            let _ = self.send(message);
        }
        let _ = self.flush();
        (self.queued() > 0).then_some(self)
    }

    /// `finish`, then up to 10 s of blocking drain, for connection threads.
    pub fn finish_blocking(self, last: Option<&ServerMessage>) {
        if let Some(mut rest) = self.finish(last) {
            let _ = rest.drain(0);
        }
    }
}
