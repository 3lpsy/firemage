use std::collections::VecDeque;

/// Terminal output addressed by absolute stream offset. Pushing past `capacity` drops the
/// oldest bytes; storage grows on demand, so an idle session costs nothing.
pub struct Ring {
    bytes: VecDeque<u8>,
    start: u64,
    capacity: usize,
}

impl Ring {
    pub fn new(capacity: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            start: 0,
            capacity,
        }
    }

    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    pub fn push(&mut self, data: &[u8]) {
        let data = if data.len() > self.capacity {
            self.start += (data.len() - self.capacity) as u64;
            &data[data.len() - self.capacity..]
        } else {
            data
        };
        let excess = (self.bytes.len() + data.len()).saturating_sub(self.capacity);
        self.bytes.drain(..excess);
        self.start += excess as u64;
        // Grow by doubling but never past `capacity`, so a ring costs at most its budget.
        let needed = self.bytes.len() + data.len();
        if needed > self.bytes.capacity() {
            let target = needed.max(self.bytes.capacity() * 2).min(self.capacity);
            self.bytes.reserve_exact(target - self.bytes.len());
        }
        self.bytes.extend(data);
    }

    #[cfg(test)]
    pub fn allocated(&self) -> usize {
        self.bytes.capacity()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Keeps only the newest `capacity` bytes and releases the rest of the storage.
    pub fn trim(&mut self, capacity: usize) {
        let excess = self.bytes.len().saturating_sub(capacity);
        self.bytes.drain(..excess);
        self.start += excess as u64;
        self.capacity = capacity;
        self.bytes.shrink_to_fit();
    }

    /// Up to `max` contiguous bytes at `offset`; `None` once `offset` has been dropped.
    pub fn read(&self, offset: u64, max: usize) -> Option<&[u8]> {
        let index = usize::try_from(offset.checked_sub(self.start)?).ok()?;
        let (front, back) = self.bytes.as_slices();
        let slice = if index < front.len() {
            &front[index..]
        } else {
            back.get(index - front.len()..).unwrap_or_default()
        };
        Some(&slice[..slice.len().min(max)])
    }

    /// The offset just past the first newline at or after `from`, or `end` when there is none.
    pub fn line_start(&self, from: u64) -> u64 {
        let skip = from.saturating_sub(self.start) as usize;
        self.bytes
            .iter()
            .skip(skip)
            .position(|&byte| byte == b'\n')
            .map_or(self.end(), |index| self.start + (skip + index + 1) as u64)
    }
}
