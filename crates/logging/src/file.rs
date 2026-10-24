use crate::{
    Format,
    render::{EventWriter, Sink, render, render_json},
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use tracing::Metadata;
use tracing_subscriber::fmt::MakeWriter;

/// How often the path is re-checked for an external rotation.
const RECHECK: Duration = Duration::from_secs(1);
/// At most one stderr warning per minute about a failing log file.
const REPORT_EVERY: Duration = Duration::from_secs(60);

static FILE: Mutex<Option<LogFile>> = Mutex::new(None);
/// 0 while detached, else `Format as u8 + 1`.
static ATTACHED: AtomicU8 = AtomicU8::new(0);

/// Opens `path` and starts writing every event to it in `format`. The path must be absolute
/// without `.` or `..`, its parent must exist, and an existing file must be a regular file
/// with one link, owned by this user; it is opened `0600`, append-only, without following links.
pub fn attach_file(path: &Path, format: Format) -> io::Result<()> {
    let file = LogFile::open(path)?;
    *FILE.lock().unwrap_or_else(PoisonError::into_inner) = Some(file);
    ATTACHED.store(format as u8 + 1, Ordering::Relaxed);
    Ok(())
}

pub(crate) fn is_attached(format: Format) -> bool {
    ATTACHED.load(Ordering::Relaxed) == format as u8 + 1
}

/// An append-only log file that follows external rotation by path.
pub(crate) struct LogFile {
    file: File,
    path: PathBuf,
    identity: (u64, u64),
    checked: Instant,
    reported: Option<Instant>,
}

impl LogFile {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        if !is_plain_absolute(path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "log path must be absolute without . or .. components",
            ));
        }
        let (file, identity) = open(path)?;
        Ok(Self {
            file,
            path: path.to_owned(),
            identity,
            checked: Instant::now(),
            reported: None,
        })
    }

    /// Appends one rendered event; failures are reported to stderr at most once a minute.
    pub(crate) fn write(&mut self, bytes: &[u8]) {
        if self.checked.elapsed() >= RECHECK {
            self.checked = Instant::now();
            self.ensure_current();
        }
        if let Err(error) = self.file.write_all(bytes) {
            self.report("cannot write log file", &error);
        }
    }

    /// Reopens the path after logrotate renamed it; keeps the old file when that fails.
    fn ensure_current(&mut self) {
        if std::fs::symlink_metadata(&self.path)
            .is_ok_and(|meta| (meta.dev(), meta.ino()) == self.identity)
        {
            return;
        }
        match open(&self.path) {
            Ok((file, identity)) => {
                self.file = file;
                self.identity = identity;
            }
            Err(error) => self.report("cannot reopen log file", &error),
        }
    }

    fn report(&mut self, what: &str, error: &io::Error) {
        if self.reported.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
            self.reported = Some(Instant::now());
            let text = format!("warning: {what} {}: {error}", self.path.display());
            crate::stderr::write_line(tracing::Level::WARN, &text);
        }
    }
}

/// `O_NONBLOCK` keeps a FIFO from blocking the open and `O_NOCTTY` keeps a terminal from
/// becoming the daemon's controlling tty; both are rejected by the regular-file check.
fn open(path: &Path) -> io::Result<(File, (u64, u64))> {
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(io::Error::other("log path is not a regular file"));
    }
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "log file is owned by another user",
        ));
    }
    // A second name could be a hard link planted to make the daemon append to another file.
    if meta.nlink() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "log file has other hard links",
        ));
    }
    if meta.mode() & 0o077 != 0 {
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    let flags = unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&file), libc::F_GETFL) };
    if flags < 0
        || unsafe {
            libc::fcntl(
                std::os::fd::AsRawFd::as_raw_fd(&file),
                libc::F_SETFL,
                flags & !libc::O_NONBLOCK,
            )
        } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((file, (meta.dev(), meta.ino())))
}

fn is_plain_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
}

/// The writer of the file layer for `format`; a no-op while that format is not attached.
pub(crate) struct FileWriter(pub(crate) Format);

pub(crate) struct FileSink(Format);

impl Sink for FileSink {
    fn write_event(&mut self, event: &[u8]) {
        if !is_attached(self.0) {
            return;
        }
        let rendered = match self.0 {
            Format::Text => render(event, ""),
            Format::Json => render_json(event),
        };
        if let Some(file) = FILE.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            file.write(rendered.as_bytes());
        }
    }
}

impl<'a> MakeWriter<'a> for FileWriter {
    type Writer = EventWriter<FileSink>;

    fn make_writer(&'a self) -> Self::Writer {
        EventWriter::new(FileSink(self.0))
    }

    fn make_writer_for(&'a self, _: &Metadata<'_>) -> Self::Writer {
        self.make_writer()
    }
}

#[cfg(test)]
#[path = "tests/file_tests.rs"]
mod tests;
