#![allow(unsafe_code)]
use anyhow::Context;
use std::{
    collections::BTreeSet,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

pub fn tls_workers() -> anyhow::Result<BTreeSet<i32>> {
    let mut children = BTreeSet::new();
    for task in std::fs::read_dir("/proc/self/task")? {
        let path = task?.path().join("children");
        let Ok(value) = std::fs::read_to_string(path) else {
            continue;
        };
        for child in value.split_whitespace() {
            let pid: i32 = child.parse()?;
            let Ok(command) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
                continue;
            };
            if command
                .split(|byte| *byte == 0)
                .any(|argument| argument == b"--internal-identity-tls-worker")
            {
                children.insert(pid);
            }
        }
    }
    Ok(children)
}

pub struct Lifetime(OwnedFd);
impl Lifetime {
    pub fn capture(pid: i32) -> anyhow::Result<Self> {
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
        anyhow::ensure!(
            fd >= 0,
            "open worker pidfd: {}",
            std::io::Error::last_os_error()
        );
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }
    pub fn is_exited(&self) -> anyhow::Result<bool> {
        let mut descriptor = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let result = unsafe { libc::poll(&mut descriptor, 1, 0) };
        anyhow::ensure!(
            result >= 0,
            "poll worker pidfd: {}",
            std::io::Error::last_os_error()
        );
        Ok(result > 0)
    }
}

pub struct Process {
    child: Child,
}
impl Process {
    pub async fn launch(path: &Path) -> anyhow::Result<Self> {
        let child = Command::new(std::env::current_exe()?)
            .arg("--fixture-vm")
            .arg("--api-sock")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?;
        let process = Self { child };
        tokio::time::timeout(Duration::from_secs(3), async {
            while tokio::net::UnixStream::connect(path).await.is_err() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        Ok(process)
    }
    pub fn pid(&self) -> i32 {
        self.child.id() as i32
    }
    pub fn start(&self) -> anyhow::Result<String> {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.child.id()))?;
        let fields = stat.rsplit_once(") ").context("fixture process stat")?.1;
        let start = fields
            .split_whitespace()
            .nth(19)
            .context("fixture process start")?;
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        Ok(format!("{}:{start}", boot.trim()))
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub fn serve() -> anyhow::Result<()> {
    let path = std::env::args().nth(3).context("fixture socket")?;
    let listener = std::os::unix::net::UnixListener::bind(path)?;
    for stream in listener.incoming() {
        drop(stream?);
    }
    Ok(())
}
