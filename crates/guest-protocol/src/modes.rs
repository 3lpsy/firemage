/// Private modes a TUI sets once and a replay must restore: application cursor keys, cursor
/// visibility, mouse reporting and bracketed paste.
const TRACKED: [u16; 7] = [1, 25, 1000, 1002, 1003, 1006, 2004];
const ALTERNATE: [u16; 3] = [1049, 1047, 47];
const MAX_PARAMS: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    /// Inside `CSI`; only `CSI ? Pm h|l` with plain parameters is applied.
    Csi,
}

/// Follows `CSI ? Pm h|l` and RIS (`ESC c`) in terminal output across chunk boundaries: the
/// alternate screen (with the offset of the sequence that entered it) and the modes in `TRACKED`.
#[derive(Debug, Clone, Default)]
pub struct TerminalModes {
    state: State,
    start: u64,
    is_private: bool,
    is_valid: bool,
    count: usize,
    params: [u16; MAX_PARAMS],
    alternate: Option<u64>,
    modes: [Option<bool>; TRACKED.len()],
}

impl TerminalModes {
    /// `offset` is the absolute stream position of `bytes[0]`.
    pub fn scan(&mut self, offset: u64, bytes: &[u8]) {
        for (index, &byte) in bytes.iter().enumerate() {
            self.state = match (self.state, byte) {
                (_, 0x1b) => {
                    self.start = offset + index as u64;
                    State::Escape
                }
                (State::Escape, b'[') => {
                    (self.is_private, self.is_valid, self.count) = (false, true, 0);
                    self.params = [0; MAX_PARAMS];
                    State::Csi
                }
                // RIS: a full reset leaves the alternate screen and restores default modes.
                (State::Escape, b'c') => {
                    self.alternate = None;
                    self.modes = Default::default();
                    State::Ground
                }
                (State::Csi, _) => self.csi(byte),
                _ => State::Ground,
            };
        }
    }

    fn csi(&mut self, byte: u8) -> State {
        let is_first = !self.is_private && self.count == 0 && self.params[0] == 0;
        match byte {
            b'?' if is_first => self.is_private = true,
            b'0'..=b'9' => {
                let param = &mut self.params[self.count];
                *param = param
                    .saturating_mul(10)
                    .saturating_add(u16::from(byte - b'0'));
            }
            b';' if self.count + 1 < MAX_PARAMS => self.count += 1,
            b'h' | b'l' => {
                if self.is_private && self.is_valid {
                    self.apply(byte == b'h');
                }
                return State::Ground;
            }
            // Other parameter and intermediate bytes make it a sequence this does not track.
            0x20..=0x3f => self.is_valid = false,
            // C0 controls execute inside a sequence without ending it.
            0x00..=0x1f => {}
            _ => return State::Ground,
        }
        State::Csi
    }

    /// Offset of the sequence that entered the alternate screen, when it is still active.
    pub fn alternate_entry(&self) -> Option<u64> {
        self.alternate
    }

    pub fn is_alternate(&self) -> bool {
        self.alternate.is_some()
    }

    /// The last set or reset of each tracked mode, as sequences to replay.
    pub fn restore(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (mode, state) in TRACKED.iter().zip(self.modes) {
            if let Some(set) = state {
                bytes.extend(format!("\x1b[?{mode}{}", if set { 'h' } else { 'l' }).as_bytes());
            }
        }
        bytes
    }

    fn apply(&mut self, set: bool) {
        for &mode in &self.params[..=self.count] {
            if ALTERNATE.contains(&mode) {
                self.alternate = if set {
                    self.alternate.or(Some(self.start))
                } else {
                    None
                };
            } else if let Some(index) = TRACKED.iter().position(|&tracked| tracked == mode) {
                self.modes[index] = Some(set);
            }
        }
    }
}
