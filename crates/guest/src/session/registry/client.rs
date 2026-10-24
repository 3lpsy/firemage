use super::owner::Owner;
use crate::session::framing::MAX_PENDING;
use firemage_guest_protocol::{
    ClientMessage, DetachReason, ServerMessage, decode_data, validate_size,
};
use std::io;

/// Frames from the current attachment.
impl Owner {
    /// Reads and applies frames; also the bytes a new attachment brought past its opening frame.
    /// Nothing is read while input is paused, so the sender blocks, but a hangup still detaches.
    pub(super) fn on_socket(&mut self, events: libc::c_short) -> io::Result<()> {
        if self.current.is_some() && self.is_input_paused() {
            let hangup = libc::POLLHUP | libc::POLLERR | libc::POLLNVAL | libc::POLLRDHUP;
            if events & hangup != 0 {
                self.detach(None);
            }
            return Ok(());
        }
        let Some(current) = &mut self.current else {
            return Ok(());
        };
        if events & (libc::POLLERR | libc::POLLNVAL) != 0 {
            self.detach(None);
            return Ok(());
        }
        let is_readable = events & (libc::POLLIN | libc::POLLHUP) != 0;
        let is_fresh = std::mem::take(&mut current.is_fresh);
        if !is_readable && !is_fresh {
            return Ok(());
        }
        let result = (|| {
            if is_readable && !current.attachment.receive()? {
                return Ok(None);
            }
            let mut messages = Vec::new();
            while let Some(message) = current.attachment.next_message()? {
                messages.push(message);
            }
            io::Result::Ok(Some(messages))
        })();
        match result {
            Ok(None) => self.detach(None),
            Ok(Some(messages)) => {
                for message in messages {
                    if self.current.is_none() {
                        break;
                    }
                    if let Err(error) = self.on_message(message) {
                        return self.attachment_failed(error);
                    }
                }
            }
            Err(error) => return self.attachment_failed(error),
        }
        Ok(())
    }

    fn on_message(&mut self, message: ClientMessage) -> io::Result<()> {
        let is_running = self.exited.is_none();
        match message {
            ClientMessage::Input { data } => {
                let data = decode_data(&data)?;
                // Nobody can read input once every slave is closed.
                if is_running && self.leader.is_some() && !self.pty_closed {
                    self.input.extend(data);
                    if self.input.len() > MAX_PENDING {
                        return Err(io::Error::other("too much pending terminal input"));
                    }
                }
            }
            ClientMessage::Resize { rows, cols } => {
                validate_size(rows, cols)?;
                if let Some(leader) = self.leader.as_ref().filter(|_| is_running) {
                    leader.resize(rows, cols)?;
                }
                if let Some(session) = &self.session {
                    session.shared().size = (rows, cols);
                }
            }
            ClientMessage::Close => self.detach(None),
            ClientMessage::Detach if self.session.is_some() => {
                self.detach(Some(ServerMessage::Detached {
                    reason: DetachReason::Requested,
                }))
            }
            ClientMessage::Detach => return Err(io::Error::other("only named sessions detach")),
            _ => {
                return Err(io::Error::other(
                    "expected Input, Resize, Detach or Close after the opening frame",
                ));
            }
        }
        Ok(())
    }

    // A named session drops only the attacher; an ephemeral one ends with it.
    pub(super) fn attachment_failed(&mut self, error: io::Error) -> io::Result<()> {
        if self.session.is_none() {
            return Err(error);
        }
        let message = error.to_string();
        self.detach(Some(ServerMessage::Error { message }));
        Ok(())
    }

    pub(super) fn lost(&mut self) -> io::Result<()> {
        if self.session.is_none() {
            return Err(io::Error::other("terminal client is too slow"));
        }
        self.detach(Some(ServerMessage::Detached {
            reason: DetachReason::Slow,
        }));
        Ok(())
    }
}
