#![allow(unsafe_code)]
use std::{
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    process::ExitStatus,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use firemage_worker_sandbox::WorkerProcess;
use tokio::sync::watch;

type Outcome = Option<std::result::Result<ExitStatus, String>>;

#[derive(Clone)]
pub(super) struct Process {
    pid: u32,
    pidfd: Arc<OwnedFd>,
    outcome: watch::Receiver<Outcome>,
    relay: Option<firemage_logging::StderrRelay>,
}

impl Process {
    // A USB ioctl may outlive SIGKILL. Keep process ownership off Tokio until the kernel releases it.
    pub fn new(child: WorkerProcess) -> Result<Self> {
        let pid = child.id();
        let relay = child.relay.clone();
        let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if descriptor < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let pidfd = Arc::new(unsafe { OwnedFd::from_raw_fd(descriptor as i32) });
        let (send, outcome) = watch::channel(None);
        let owned = pidfd.clone();
        std::thread::Builder::new()
            .name("usbfs-reaper".into())
            .spawn(move || {
                let mut child = child.into_child();
                let mut reported_error = false;
                loop {
                    match child.wait() {
                        Ok(status) => {
                            send.send_replace(Some(Ok(status)));
                            break;
                        }
                        Err(error) => {
                            // An observation error is not proof that the process or its USB file has exited.
                            if !reported_error {
                                send.send_replace(Some(Err(error.to_string())));
                                reported_error = true;
                            }
                            let mut state = libc::pollfd {
                                fd: owned.as_raw_fd(),
                                events: libc::POLLIN,
                                revents: 0,
                            };
                            if unsafe { libc::poll(&mut state, 1, 0) } > 0
                                && state.revents & libc::POLLIN != 0
                            {
                                break;
                            }
                            signal(&owned);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            })
            .context("start USBFS process reaper")?;
        Ok(Self {
            pid,
            pidfd,
            outcome,
            relay,
        })
    }

    /// Logs an unexpected exit with the adapter's last stderr lines; the status error stays terse.
    pub async fn report_exit(&self, status: Option<ExitStatus>) {
        if let Some(relay) = &self.relay {
            relay.report_exit(status, false).await;
        }
    }

    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn kill(&self) {
        signal(&self.pidfd);
    }

    pub async fn exited(&self) -> Result<ExitStatus> {
        let mut outcome = self.outcome.clone();
        loop {
            if let Some(result) = outcome.borrow().clone() {
                return result.map_err(anyhow::Error::msg);
            }
            outcome.changed().await.context("USBFS reaper stopped")?;
        }
    }

    pub async fn wait(&self, timeout: Duration) -> Result<ExitStatus> {
        tokio::time::timeout(timeout, self.exited())
            .await
            .context("USBFS process still owns its device after shutdown deadline")?
    }
}

fn signal(pidfd: &OwnedFd) {
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            libc::SIGKILL,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        );
    }
}

pub(super) struct ProcessGuard(pub Process);

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        self.0.kill();
    }
}
