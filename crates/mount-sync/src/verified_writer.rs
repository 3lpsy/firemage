use sha2::{Digest, Sha256};
use std::io::{self, Write};

/// Hashes exactly the logical bytes accepted by staging, including sparse zero ranges.
pub(crate) struct VerifiedWriter<W> {
    inner: W,
    hasher: Sha256,
    written: u64,
    expected: u64,
}

impl<W: Write> VerifiedWriter<W> {
    pub(crate) fn new(inner: W, expected: u64) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            written: 0,
            expected,
        }
    }

    pub(crate) fn finish(self, digest: [u8; 32]) -> io::Result<()> {
        if self.written != self.expected || <[u8; 32]>::from(self.hasher.finalize()) != digest {
            return Err(io::Error::other(
                "mount captured content digest or size mismatch",
            ));
        }
        Ok(())
    }
}

impl<W: Write> Write for VerifiedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.expected - self.written {
            return Err(io::Error::other(
                "mount endpoint exceeded declared content size",
            ));
        }
        let count = self.inner.write(bytes)?;
        self.hasher.update(&bytes[..count]);
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
#[path = "tests/verified_writer_tests.rs"]
mod tests;
