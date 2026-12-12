use std::time::Duration;

/// A lone prefix byte (Ctrl-P in shell history, say) is forwarded after this long.
pub const HOLD: Duration = Duration::from_millis(300);
pub const DEFAULT_KEYS: &str = "ctrl-p,ctrl-q";
const MAX_KEYS: usize = 8;
const INTERRUPT: u8 = 3;
const PREFIX: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum InterruptMode {
    Detach,
    Forward,
}

/// A detach sequence in docker's grammar: comma-separated `ctrl-[a-z@[\]^_]` or single
/// printable ASCII characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachKeys(Vec<u8>);

impl DetachKeys {
    /// `None` for an empty string, which turns detach keys off.
    pub fn parse(text: &str) -> anyhow::Result<Option<Self>> {
        if text.is_empty() {
            return Ok(None);
        }
        let keys = text
            .split(',')
            .map(key)
            .collect::<Option<Vec<u8>>>()
            .filter(|keys| keys.len() <= MAX_KEYS)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "detach keys are up to 8 comma-separated ctrl-<a-z@[\\]^_> or printable characters"
                )
            })?;
        Ok(Some(Self(keys)))
    }

    pub fn ensure_compatible(&self, interrupt: InterruptMode) -> anyhow::Result<()> {
        anyhow::ensure!(
            interrupt == InterruptMode::Forward
                || (!self.0.contains(&INTERRUPT) && self.0.as_slice() != [PREFIX]),
            "detach keys conflict with Ctrl+C or ctrl-p,ctrl-c; choose other keys or --interrupt forward"
        );
        Ok(())
    }
}

fn key(text: &str) -> Option<u8> {
    match text.as_bytes() {
        [byte] if byte.is_ascii_graphic() || *byte == b' ' => Some(*byte),
        [b'c', b't', b'r', b'l', b'-', byte] => match byte {
            b'a'..=b'z' => Some(byte - b'a' + 1),
            b'@' | b'[' | b'\\' | b']' | b'^' | b'_' => Some(byte - b'@'),
            _ => None,
        },
        _ => None,
    }
}

/// Finds the detach sequence in terminal input. A matching prefix is held back and forwarded
/// unchanged when the next byte breaks the sequence or the hold times out.
#[derive(Debug)]
pub struct DetachMatcher {
    keys: Vec<u8>,
    held: Vec<u8>,
    interrupt: InterruptMode,
}

impl DetachMatcher {
    pub fn new(keys: Option<DetachKeys>, interrupt: InterruptMode) -> Self {
        Self {
            keys: keys.map_or_else(Vec::new, |keys| keys.0),
            held: Vec::new(),
            interrupt,
        }
    }

    /// Bytes to forward now, and whether the sequence completed. Input after a completed
    /// sequence in the same read is dropped.
    pub fn feed(&mut self, input: &[u8]) -> (Vec<u8>, bool) {
        if self.keys.is_empty() && self.interrupt == InterruptMode::Forward {
            return (input.to_vec(), false);
        }
        let mut forward = Vec::with_capacity(input.len());
        for &byte in input {
            if self.interrupt == InterruptMode::Detach && byte == INTERRUPT {
                if self.held.last() != Some(&PREFIX) {
                    self.held.clear();
                    return (forward, true);
                }
                self.held.pop();
                forward.append(&mut self.held);
                forward.push(INTERRUPT);
                continue;
            }
            self.held.push(byte);
            // Keep the longest suffix that still starts the sequence, so `a,a,b` matches `aaab`.
            let keep = (0..=self.held.len())
                .rev()
                .find(|&count| {
                    let suffix = &self.held[self.held.len() - count..];
                    self.keys.starts_with(suffix)
                        || (self.interrupt == InterruptMode::Detach && [PREFIX].starts_with(suffix))
                })
                .unwrap_or(0);
            forward.extend(self.held.drain(..self.held.len() - keep));
            if !self.keys.is_empty() && self.held == self.keys {
                self.held.clear();
                return (forward, true);
            }
        }
        (forward, false)
    }

    pub fn is_holding(&self) -> bool {
        !self.held.is_empty()
    }

    /// Releases a held prefix, for the hold timeout.
    pub fn flush(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }
}
