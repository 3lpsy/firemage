use super::{
    attachment::{Attachment, WINDOW},
    replay::Cursor,
    ring::Ring,
};
use firemage_guest_protocol::{
    MAX_DATA_BYTES, ServerMessage, SessionExit, SessionInfo, TerminalModes, encode_data,
};
use std::{io, time::Instant};

/// A named session whose process exited while detached: its output, status and listing entry.
/// The next attach replays it and receives `Exit`; it holds no process or file descriptor.
pub struct Tombstone {
    pub info: SessionInfo,
    pub ring: Ring,
    pub modes: TerminalModes,
    pub since: Instant,
}

impl Tombstone {
    /// Runs on the connection thread; a named entry is already removed, `main` keeps its own.
    pub fn replay(&self, mut attachment: Attachment, scrollback: usize) -> io::Result<()> {
        let greeting = attachment.greeting.clone();
        attachment.send(&greeting)?;
        let mut cursor = Cursor::replay(&self.ring, &self.modes, scrollback, false);
        while let Some(chunk) = cursor
            .next(&self.ring, MAX_DATA_BYTES)
            .map_err(|_| io::Error::other("scrollback changed during replay"))?
        {
            attachment.send(&ServerMessage::Output {
                data: encode_data(&chunk),
            })?;
            attachment.drain(WINDOW)?;
        }
        let exit = self.info.exit.unwrap_or(SessionExit {
            code: None,
            signal: None,
        });
        attachment.send(&ServerMessage::Exit {
            code: exit.code,
            signal: exit.signal,
        })?;
        attachment.drain(0)
    }
}
