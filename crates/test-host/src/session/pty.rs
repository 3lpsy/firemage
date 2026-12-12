//! Private PTY helpers: answering password prompts (`user bootstrap`) and driving interactive
//! CLI shells (`vm shell`, `vm attach`) with window resizes and detach/exit observation.
#![allow(unsafe_code)]

use anyhow::{Context, bail};
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

/// A child attached to a private PTY on stdin, stdout and stderr, with its captured transcript.
pub struct PtyChild {
    child: Child,
    terminal: File,
    transcript: Vec<u8>,
}

impl PtyChild {
    /// Spawns `command` as session leader on a new PTY sized to `rows` x `cols`.
    pub fn spawn(command: &mut Command, rows: u16, cols: u16) -> anyhow::Result<Self> {
        let (master, slave) = open_pty(Some((rows, cols)))?;
        command
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        attach_controlling_terminal(command);
        let child = command.spawn().context("PTY command did not start")?;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(Self {
            child,
            terminal: File::from(master),
            transcript: Vec::new(),
        })
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> anyhow::Result<()> {
        self.terminal.write_all(bytes)?;
        Ok(self.terminal.flush()?)
    }

    /// Updates the PTY window size (`TIOCSWINSZ`), delivering `SIGWINCH` to the child.
    pub fn resize(&self, rows: u16, cols: u16) -> anyhow::Result<()> {
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: `self.terminal` is an open PTY master fd and `size` is a valid winsize.
        let rc = unsafe { libc::ioctl(self.terminal.as_raw_fd(), libc::TIOCSWINSZ, &size) };
        anyhow::ensure!(rc == 0, "TIOCSWINSZ: {}", std::io::Error::last_os_error());
        Ok(())
    }

    fn wait_until_exit_or(
        &mut self,
        marker: Option<&str>,
        timeout: Duration,
    ) -> anyhow::Result<Option<ExitStatus>> {
        let deadline = Instant::now() + timeout;
        loop {
            while self.read_once(0).unwrap_or(false) {}
            if marker.is_some_and(|m| self.output().contains(m)) {
                return Ok(None);
            }
            if let Some(status) = self.child.try_wait()? {
                while self.read_once(0).unwrap_or(false) {}
                if marker.is_some_and(|m| self.output().contains(m)) {
                    return Ok(None);
                }
                anyhow::ensure!(
                    marker.is_none(),
                    "PTY exited ({status}) before {marker:?}: {}",
                    crate::process::tail(&self.transcript)
                );
                return Ok(Some(status));
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                bail!(
                    "PTY timed out ({marker:?}): {}",
                    crate::process::tail(&self.transcript)
                );
            }
            self.read_once(50)?;
        }
    }

    /// Reads until the transcript contains `marker`, or fails on early exit or timeout.
    pub fn wait_for(&mut self, marker: &str, timeout: Duration) -> anyhow::Result<()> {
        self.wait_until_exit_or(Some(marker), timeout).map(|_| ())
    }

    /// Drains output until the child exits; kills and fails if `timeout` expires.
    pub fn wait_exit(&mut self, timeout: Duration) -> anyhow::Result<ExitStatus> {
        self.wait_until_exit_or(None, timeout)?
            .context("PTY wait returned without exit status")
    }

    pub fn output(&self) -> String {
        String::from_utf8_lossy(&self.transcript).into_owned()
    }

    fn read_once(&mut self, wait_ms: i32) -> anyhow::Result<bool> {
        if !is_readable(&self.terminal, wait_ms)? {
            return Ok(false);
        }
        let mut buffer = [0u8; 4096];
        match self.terminal.read(&mut buffer) {
            Ok(0) => Ok(false),
            Ok(read) => {
                self.transcript.extend_from_slice(&buffer[..read]);
                Ok(true)
            }
            // Linux PTY masters report EIO once the slave side closes.
            Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for PtyChild {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Runs `command` with stdin and stderr on a new PTY, answering `prompts` password prompts.
pub fn answer_password_prompts(
    command: &mut Command,
    password: &str,
    prompts: usize,
    timeout: Duration,
) -> anyhow::Result<Vec<u8>> {
    let (master, slave) = open_pty(None)?;
    command
        .stdin(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave))
        .stdout(Stdio::piped());
    attach_controlling_terminal(command);
    let mut child = command.spawn().context("prompted command did not start")?;
    // Drop this process's copies so the master reads EOF once the child exits.
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let mut stdout = child.stdout.take().context("prompted stdout")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let mut terminal = File::from(master);
    let mut seen = Vec::new();
    let mut sent = 0;
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("prompted command timed out");
        }
        if is_readable(&terminal, 100)? {
            let mut buffer = [0u8; 4096];
            match terminal.read(&mut buffer) {
                Ok(read) => seen.extend_from_slice(&buffer[..read]),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        if sent < prompts && seen.windows(9).any(|window| window == b"assword: ") {
            std::thread::sleep(Duration::from_millis(50));
            terminal.write_all(format!("{password}\n").as_bytes())?;
            sent += 1;
            seen.clear();
        }
    };
    let stdout = reader.join().unwrap_or_default();
    anyhow::ensure!(
        status.success() && sent == prompts,
        "prompted command failed ({status}, {sent} of {prompts} prompts): {}",
        crate::process::tail(&seen)
    );
    Ok(stdout)
}

fn attach_controlling_terminal(command: &mut Command) {
    // SAFETY: setsid and TIOCSCTTY are async-signal-safe and make the PTY the controlling terminal.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn open_pty(size: Option<(u16, u16)>) -> anyhow::Result<(OwnedFd, OwnedFd)> {
    let (mut master, mut slave) = (-1, -1);
    let initial = size.map(|(ws_row, ws_col)| libc::winsize {
        ws_row,
        ws_col,
        ws_xpixel: 0,
        ws_ypixel: 0,
    });
    let ptr = initial
        .as_ref()
        .map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: openpty writes two new descriptors that this function then owns.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            ptr,
        )
    };
    anyhow::ensure!(rc == 0, "openpty: {}", std::io::Error::last_os_error());
    // SAFETY: both descriptors are open and owned by nothing else.
    Ok(unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) })
}

fn is_readable(file: &File, wait_ms: i32) -> anyhow::Result<bool> {
    let mut poll = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for the duration of the call.
    let ready = unsafe { libc::poll(&mut poll, 1, wait_ms) };
    Ok(ready > 0 && poll.revents & (libc::POLLIN | libc::POLLHUP) != 0)
}
