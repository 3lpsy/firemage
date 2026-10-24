use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
};

/// Writes a new file without allocating zero-filled extents; logical bytes remain unchanged.
pub struct SparseWriter<'a> {
    file: &'a mut File,
    position: u64,
    limit: u64,
}

impl<'a> SparseWriter<'a> {
    pub fn new(file: &'a mut File, limit: u64) -> Self {
        Self {
            file,
            position: 0,
            limit,
        }
    }
    pub fn finish(&mut self) -> io::Result<()> {
        self.file.set_len(self.position)
    }
}

impl Write for SparseWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let end = self
            .position
            .checked_add(bytes.len() as u64)
            .filter(|end| *end <= self.limit && *end <= i64::MAX as u64)
            .ok_or_else(|| io::Error::other("mount endpoint exceeded declared content size"))?;
        for chunk in bytes.chunks(65536) {
            if chunk.iter().all(|byte| *byte == 0) {
                self.file.seek(SeekFrom::Current(chunk.len() as i64))?;
            } else {
                self.file.write_all(chunk)?;
            }
        }
        self.position = end;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
