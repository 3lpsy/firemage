use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

/// Lines a tail keeps for exit reports.
pub(crate) const TAIL_LINES: usize = 8;
/// Bytes kept of each tail line.
pub(crate) const TAIL_LINE_BYTES: usize = 512;

/// The last lines a process wrote, for exit reports.
#[derive(Default)]
pub(crate) struct Tail(VecDeque<String>);

impl Tail {
    pub(crate) fn push(&mut self, line: &str) {
        if self.0.len() == TAIL_LINES {
            self.0.pop_front();
        }
        self.0.push_back(truncate(line, TAIL_LINE_BYTES).to_owned());
    }

    pub(crate) fn lines(&self) -> Vec<String> {
        self.0.iter().cloned().collect()
    }
}

/// The last `count` non-empty lines of `text`, each cut to `TAIL_LINE_BYTES`, with control
/// characters replaced and credentials scrubbed. For diagnostics shown in logs.
pub fn last_lines(text: &str, count: usize) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .rev()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .take(count)
        .map(|line| {
            // Cut last, so the cap holds after replacements and credentials are seen whole.
            let clean = firemage_redact::scrub(&sanitize(line)).into_owned();
            truncate(&clean, TAIL_LINE_BYTES).to_owned()
        })
        .collect();
    lines.reverse();
    lines
}

/// `last_lines` of the final `max_bytes` of a file, such as a VMM's stderr log. Opens without
/// following links or blocking on a FIFO.
pub fn file_tail(path: &Path, count: usize, max_bytes: u64) -> io::Result<Vec<String>> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let length = file.seek(SeekFrom::End(0))?;
    file.seek(SeekFrom::Start(length.saturating_sub(max_bytes)))?;
    let mut bytes = Vec::new();
    File::take(file, max_bytes).read_to_end(&mut bytes)?;
    Ok(last_lines(&String::from_utf8_lossy(&bytes), count))
}

/// Control characters but tab, and the Unicode line separators, become U+FFFD.
pub(crate) fn sanitize(line: &str) -> String {
    line.chars()
        .map(|c| match c {
            '\t' => c,
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// At most `max` bytes of `text`, cut at a character boundary.
pub(crate) fn truncate(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
#[path = "tests/tail_tests.rs"]
mod tests;
