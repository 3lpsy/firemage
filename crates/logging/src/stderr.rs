#![allow(unsafe_code)]
use crate::render::{EventWriter, Sink, render};
use std::{
    io::Write,
    sync::atomic::{AtomicU8, Ordering},
};
use tracing::{Level, Metadata};
use tracing_subscriber::fmt::MakeWriter;

/// How stderr is read, which decides timestamps, colour and the journal priority prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Plain text with timestamps: pipes, CI capture, tests.
    Plain = 0,
    /// systemd's journal: `<N>` priority prefix on every line, no timestamps.
    Journal = 1,
    /// A terminal: colour and timestamps.
    Terminal = 2,
    /// A sandboxed worker writing to its parent's relay: level and target only.
    Worker = 3,
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Plain as u8);

pub(crate) fn set_mode(mode: Mode) {
    MODE.store(mode as u8, Ordering::Relaxed);
}

fn mode() -> Mode {
    match MODE.load(Ordering::Relaxed) {
        1 => Mode::Journal,
        2 => Mode::Terminal,
        3 => Mode::Worker,
        _ => Mode::Plain,
    }
}

/// Server and CLI detection; workers set `Mode::Worker` and never probe their descriptors.
pub(crate) fn detect() -> Mode {
    if is_journal() {
        Mode::Journal
    } else if unsafe { libc::isatty(2) } == 1 {
        Mode::Terminal
    } else {
        Mode::Plain
    }
}

/// systemd sets `JOURNAL_STREAM=<dev>:<inode>` for the stream it connected to stderr.
fn is_journal() -> bool {
    let Some(value) = std::env::var_os("JOURNAL_STREAM") else {
        return false;
    };
    let Some((device, inode)) = value.to_str().and_then(|value| value.split_once(':')) else {
        return false;
    };
    let (Ok(device), Ok(inode)) = (device.parse::<u64>(), inode.parse::<u64>()) else {
        return false;
    };
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(2, stat.as_mut_ptr()) } != 0 {
        return false;
    }
    let stat = unsafe { stat.assume_init() };
    stat.st_dev == device && stat.st_ino == inode
}

/// The journal priority prefix for `level`, empty off the journal.
fn prefix(level: Level) -> &'static str {
    if mode() != Mode::Journal {
        return "";
    }
    match level {
        Level::ERROR => "<3>",
        Level::WARN => "<4>",
        Level::INFO => "<6>",
        _ => "<7>",
    }
}

/// Writes `text` as one scrubbed, indented stderr record regardless of any filter.
pub(crate) fn write_line(level: Level, text: &str) {
    Stderr(prefix(level)).write_event(line(mode(), level, text).as_bytes());
}

/// A worker's line leads with its level, which the parent's relay re-emits it at.
pub(crate) fn line(mode: Mode, level: Level, text: &str) -> std::borrow::Cow<'_, str> {
    match mode {
        Mode::Worker => format!("{level} {text}").into(),
        _ => text.into(),
    }
}

pub(crate) struct Stderr(&'static str);

impl Sink for Stderr {
    fn write_event(&mut self, event: &[u8]) {
        let rendered = render(event, self.0);
        let _ = std::io::stderr().lock().write_all(rendered.as_bytes());
    }
}

/// The stderr layer's writer.
pub(crate) struct StderrWriter;

impl<'a> MakeWriter<'a> for StderrWriter {
    type Writer = EventWriter<Stderr>;

    fn make_writer(&'a self) -> Self::Writer {
        EventWriter::new(Stderr(prefix(Level::INFO)))
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Self::Writer {
        EventWriter::new(Stderr(prefix(*meta.level())))
    }
}
