use std::io::{self, Write};

/// One formatted event as written: credentials scrubbed, and every line break (including the
/// ones Python's `splitlines` honours) turned into a newline, `prefix` and a two-space indent.
/// So no physical line but an event's first starts at column 0, and none starts with `{`.
pub(crate) fn render(event: &[u8], prefix: &str) -> String {
    let text = String::from_utf8_lossy(event);
    let text = firemage_redact::scrub(&text);
    let body = text.strip_suffix('\n').unwrap_or(&text);
    let mut output = String::with_capacity(body.len() + prefix.len() + 1);
    output.push_str(prefix);
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if !is_line_break(c) {
            output.push(c);
            continue;
        }
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
        }
        output.push('\n');
        output.push_str(prefix);
        output.push_str("  ");
    }
    output.push('\n');
    output
}

/// A JSON line, scrubbed. serde_json escapes C0 controls itself; the line breaks it leaves raw
/// are escaped here so the record stays one line.
pub(crate) fn render_json(event: &[u8]) -> String {
    let text = String::from_utf8_lossy(event);
    let text = firemage_redact::scrub(&text);
    let body = text.strip_suffix('\n').unwrap_or(&text);
    let mut output = String::with_capacity(body.len() + 1);
    for c in body.chars() {
        match c {
            '\u{85}' | '\u{2028}' | '\u{2029}' => output.push_str(&format!("\\u{:04x}", c as u32)),
            '\n' => output.push_str("\\n"),
            c => output.push(c),
        }
    }
    output.push('\n');
    output
}

fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\u{0b}'
            | '\u{0c}'
            | '\u{1c}'
            | '\u{1d}'
            | '\u{1e}'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// Where a finished event goes.
pub(crate) trait Sink {
    fn write_event(&mut self, event: &[u8]);
}

/// Buffers one formatted event and hands it to its sink when the formatter drops the writer,
/// so the scrubber sees the whole event and the sink receives it in one write.
pub(crate) struct EventWriter<S: Sink> {
    buffer: Vec<u8>,
    sink: S,
}

impl<S: Sink> EventWriter<S> {
    pub(crate) fn new(sink: S) -> Self {
        Self {
            buffer: Vec::new(),
            sink,
        }
    }
}

impl<S: Sink> Write for EventWriter<S> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<S: Sink> Drop for EventWriter<S> {
    fn drop(&mut self) {
        if !self.buffer.is_empty() {
            self.sink.write_event(&self.buffer);
        }
    }
}

#[cfg(test)]
#[path = "tests/render_tests.rs"]
mod tests;
