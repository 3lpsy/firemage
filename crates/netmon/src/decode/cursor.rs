//! Bounds-checked big-endian reader; every read past the end yields `None`.
pub(super) struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    pub fn u8(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    pub fn u24(&mut self) -> Option<usize> {
        Some(
            (usize::from(self.u8()?) << 16)
                | (usize::from(self.u8()?) << 8)
                | usize::from(self.u8()?),
        )
    }

    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let slice = self.bytes.get(self.pos..self.pos.checked_add(len)?)?;
        self.pos += len;
        Some(slice)
    }

    pub fn skip(&mut self, len: usize) -> Option<()> {
        self.take(len).map(|_| ())
    }
}

/// Printable ASCII of bounded length, as hostnames and ALPN ids must be.
pub(super) fn ascii_string(bytes: &[u8], max: usize) -> Option<String> {
    if bytes.is_empty() || bytes.len() > max {
        return None;
    }
    if !bytes.iter().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    String::from_utf8(bytes.to_vec()).ok()
}
