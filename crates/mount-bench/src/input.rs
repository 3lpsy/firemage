use std::{
    fs::OpenOptions,
    io::{self, BufRead, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub fn read_file(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected regular benchmark file"));
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::other("benchmark input exceeds limit"));
    }
    Ok(bytes)
}

pub fn line(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(io::Error::other("truncated benchmark command"))
            };
        }
        let end = bytes.iter().position(|b| *b == b'\n');
        let length = end.map_or(bytes.len(), |n| n + 1);
        if line.len() + length > 65536 {
            return Err(io::Error::other("benchmark command exceeds limit"));
        }
        line.extend_from_slice(&bytes[..length]);
        reader.consume(length);
        if end.is_some() {
            return Ok(Some(line));
        }
    }
}

#[cfg(test)]
#[path = "tests/input_tests.rs"]
mod tests;
