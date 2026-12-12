#![allow(unsafe_code)]
use std::{
    io::Write,
    os::fd::AsRawFd,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// Turns off mouse tracking, bracketed paste and application cursor keys, shows the cursor and
/// resets SGR. `?1049l` only goes out while the remote holds the alternate screen: xterm
/// restores a stale saved cursor on it even off the alt screen.
pub const RESET_MODES: &str =
    "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?1l\x1b>\x1b[?25h\x1b[0m";
const LEAVE_ALTERNATE: &str = "\x1b[?1049l";

// Saved for the panic hook, which cannot reach the guard.
static ORIGINAL: OnceLock<libc::termios> = OnceLock::new();
static RESTORED: AtomicBool = AtomicBool::new(false);
static ALTERNATE: AtomicBool = AtomicBool::new(false);

/// Records whether remote output left the local terminal on the alternate screen.
pub fn set_alternate(is_alternate: bool) {
    ALTERNATE.store(is_alternate, Ordering::SeqCst);
}

/// Raw mode on stdin; restored by `restore`, by `Drop` and by the panic hook.
pub struct RawTerminal;

impl RawTerminal {
    pub fn enter() -> anyhow::Result<Self> {
        let mut original: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(0, &mut original) } < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let _ = ORIGINAL.set(original);
        let mut raw = original;
        unsafe { libc::cfmakeraw(&mut raw) };
        if unsafe { libc::tcsetattr(0, libc::TCSANOW, &raw) } < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        RESTORED.store(false, Ordering::SeqCst);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous(info);
        }));
        Ok(Self)
    }

    /// Idempotent; `std::process::exit` skips `Drop`, so callers restore explicitly.
    pub fn restore(&self) {
        restore_terminal();
    }
}

impl Drop for RawTerminal {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn restore_terminal() {
    if RESTORED.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(original) = ORIGINAL.get() {
        unsafe { libc::tcsetattr(0, libc::TCSADRAIN, original) };
    }
    // Remote bytes only changed local modes if they reached a terminal.
    let mut stdout = std::io::stdout();
    if std::io::IsTerminal::is_terminal(&stdout) {
        let _ = stdout.write_all(RESET_MODES.as_bytes());
        if ALTERNATE.load(Ordering::SeqCst) {
            let _ = stdout.write_all(LEAVE_ALTERNATE.as_bytes());
        }
        let _ = stdout.flush();
    }
}

pub fn ensure_interactive(is_terminal: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        is_terminal,
        "vm shell needs an interactive terminal on stdin"
    );
    Ok(())
}

/// The local size from stdin, then stdout; 24x80 when neither reports one.
pub fn window_size() -> (u16, u16) {
    [std::io::stdin().as_raw_fd(), std::io::stdout().as_raw_fd()]
        .into_iter()
        .find_map(|fd| {
            let mut size: libc::winsize = unsafe { std::mem::zeroed() };
            let is_known = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut size) } == 0
                && size.ws_row > 0
                && size.ws_col > 0;
            is_known.then(|| clamp_size(size.ws_row, size.ws_col))
        })
        .unwrap_or((24, 80))
}

/// Terminal sizes the guest accepts: 0 means unknown (24x80), otherwise 1..=1000.
pub fn clamp_size(rows: u16, cols: u16) -> (u16, u16) {
    if rows == 0 || cols == 0 {
        return (24, 80);
    }
    (rows.min(1000), cols.min(1000))
}
