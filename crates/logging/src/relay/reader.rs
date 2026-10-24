use crate::tail::sanitize;
use std::{
    io::{self, BufRead, BufReader, Read},
    time::Instant,
};
use tracing::Level;

/// Longest relayed line; the rest up to the next newline is dropped.
pub(crate) const MAX_LINE: usize = 4096;
const BURST: f64 = 200.0;
const PER_SECOND: f64 = 50.0;
/// A line costs one token per started 256 bytes, so long lines cannot fill a disk faster.
const TOKEN_BYTES: usize = 256;

/// Token bucket over relayed lines: a burst of 200 short lines, then 50 a second, which caps a
/// worker at about 12 KiB a second however long its lines are.
pub(crate) struct Limiter {
    tokens: f64,
    at: Instant,
    dropped: u64,
}

impl Limiter {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            tokens: BURST,
            at: now,
            dropped: 0,
        }
    }

    /// Whether a line of `bytes` may be emitted at `now`; refused lines are counted.
    pub(crate) fn is_allowed(&mut self, now: Instant, bytes: usize) -> bool {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        self.tokens = (self.tokens + elapsed * PER_SECOND).min(BURST);
        self.at = now;
        let cost = (1 + bytes / TOKEN_BYTES) as f64;
        if self.tokens >= cost {
            self.tokens -= cost;
            true
        } else {
            self.dropped += 1;
            false
        }
    }

    /// Lines refused since the last call.
    pub(crate) fn take_dropped(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
    }
}

/// Splits `source` into lines of at most `MAX_LINE` bytes and drains it to EOF, so a worker
/// never blocks on a full pipe and never makes the parent allocate without bound.
pub(crate) fn read_lines(source: impl Read, mut on_line: impl FnMut(&[u8])) {
    let mut reader = BufReader::with_capacity(8192, source);
    let mut line = Vec::with_capacity(256);
    let mut is_overflowing = false;
    loop {
        let buffer = match reader.fill_buf() {
            Ok([]) => break,
            Ok(buffer) => buffer,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let newline = buffer.iter().position(|byte| *byte == b'\n');
        let chunk = &buffer[..newline.unwrap_or(buffer.len())];
        if !is_overflowing {
            let room = MAX_LINE - line.len();
            line.extend_from_slice(&chunk[..chunk.len().min(room)]);
            is_overflowing = chunk.len() > room;
        }
        let consumed = chunk.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            on_line(&line);
            line.clear();
            is_overflowing = false;
        }
    }
    if !line.is_empty() {
        on_line(&line);
    }
}

/// One relayed line and the level it is re-emitted at.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) level: Level,
    pub(crate) text: String,
}

/// A worker's own events start with their level, which is stripped. An indented line continues
/// the previous event; anything else (std errors, panics, dbus-daemon) is a warning.
pub(crate) fn classify(raw: &[u8], previous: Option<Level>) -> Option<Line> {
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let text = sanitize(&String::from_utf8_lossy(raw));
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (word, rest) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
    let level = match word {
        "TRACE" => Some(Level::TRACE),
        "DEBUG" => Some(Level::DEBUG),
        "INFO" => Some(Level::INFO),
        "WARN" => Some(Level::WARN),
        "ERROR" => Some(Level::ERROR),
        _ => None,
    };
    Some(match (level, previous) {
        (Some(level), _) => Line {
            level,
            text: rest.trim_start().to_owned(),
        },
        (None, Some(previous)) if text.starts_with("  ") => Line {
            level: previous,
            text: trimmed.to_owned(),
        },
        _ => Line {
            level: Level::WARN,
            text: trimmed.to_owned(),
        },
    })
}
