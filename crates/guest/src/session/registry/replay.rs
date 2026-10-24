use super::ring::Ring;
use firemage_guest_protocol::TerminalModes;
use std::borrow::Cow;

/// Enters a fresh alternate screen for a TUI whose own entry has scrolled out of the replay.
const ALTERNATE_PRELUDE: &[u8] = b"\x1b[?1049h\x1b[H\x1b[2J";

/// The attacher fell behind the ring and lost output.
#[derive(Debug)]
pub struct Lost;

/// An attachment's read position: ring bytes up to an optional stop, where synthesized bytes
/// are sent and reading resumes at another offset. Replay and live output share this path.
pub struct Cursor {
    offset: u64,
    stop: Option<Stop>,
}

struct Stop {
    at: u64,
    bytes: Vec<u8>,
    resume: u64,
}

impl Cursor {
    /// Live output only, from `offset`.
    pub fn live(offset: u64) -> Self {
        Self { offset, stop: None }
    }

    /// Replays the last `scrollback` bytes from a line start. In the alternate screen, only the
    /// primary-screen history before its entry is replayed, then a clean alternate screen.
    /// A `running` session also gets its tracked modes back.
    pub fn replay(ring: &Ring, modes: &TerminalModes, scrollback: usize, running: bool) -> Self {
        let end = ring.end();
        let mut from = ring.start().max(end.saturating_sub(scrollback as u64));
        if from > 0 {
            from = ring.line_start(from);
        }
        let restore = if running { modes.restore() } else { Vec::new() };
        let stop = match modes.alternate_entry() {
            Some(entry) => Stop {
                at: entry.clamp(from, end),
                bytes: [ALTERNATE_PRELUDE.to_vec(), restore].concat(),
                resume: end,
            },
            None => Stop {
                at: end,
                bytes: restore,
                resume: end,
            },
        };
        Self {
            offset: from,
            stop: Some(stop),
        }
    }

    /// The next chunk of at most `max` bytes, or `None` when caught up with the ring.
    pub fn next<'a>(&mut self, ring: &'a Ring, max: usize) -> Result<Option<Cow<'a, [u8]>>, Lost> {
        let mut limit = max;
        if let Some(stop) = &mut self.stop {
            if self.offset >= stop.at {
                let bytes = std::mem::take(&mut stop.bytes);
                self.offset = stop.resume;
                self.stop = None;
                if !bytes.is_empty() {
                    return Ok(Some(Cow::Owned(bytes)));
                }
            } else {
                limit = limit.min((stop.at - self.offset) as usize);
            }
        }
        let chunk = ring.read(self.offset, limit).ok_or(Lost)?;
        if chunk.is_empty() {
            return Ok(None);
        }
        self.offset += chunk.len() as u64;
        Ok(Some(Cow::Borrowed(chunk)))
    }

    /// Ring bytes not yet handed out; past the ring's capacity they are lost.
    pub fn lag(&self, ring: &Ring) -> u64 {
        ring.end().saturating_sub(self.offset)
    }

    /// Whether everything in the ring has been handed out.
    pub fn is_caught_up(&self, ring: &Ring) -> bool {
        self.stop.is_none() && self.offset >= ring.end()
    }
}
