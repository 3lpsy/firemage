use anyhow::Result;
use std::os::unix::process::CommandExt;
use std::{
    ffi::OsStr,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};
pub(crate) struct Processes(pub Vec<Child>);
impl Drop for Processes {
    fn drop(&mut self) {
        for child in self.0.iter_mut().rev() {
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub(crate) fn free_port() -> Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
}
/// Runs `program` under a shell that leads its process group. When the spawning test thread
/// dies, even by SIGKILL, the kernel signals the shell and it kills the group, browser included.
pub(crate) fn guarded(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new("sh");
    command
        .args(["-c", r#"trap 'kill -KILL 0' TERM; "$@" & wait $!"#, "sh"])
        .arg(program);
    // SAFETY: prctl is async-signal-safe and changes only the forked child.
    unsafe {
        command.pre_exec(|| {
            match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    command
}
pub(crate) fn logged(command: &mut Command, path: PathBuf) -> Result<Child> {
    let log = std::fs::File::create(path)?;
    // Dedicated groups include Chromium descendants without touching other browsers.
    Ok(command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?)
}
pub(crate) fn browser_path() -> Option<String> {
    if let Ok(path) = std::env::var("FIREMAGE_E2E_BROWSER_PATH")
        && std::path::Path::new(&path).is_file()
    {
        return Some(path);
    }
    [
        "/usr/bin/chromium-browser",
        "/usr/bin/chromium",
        "/usr/bin/google-chrome",
        "/opt/chrome-headless-shell/chrome-headless-shell",
    ]
    .into_iter()
    .find(|path| std::path::Path::new(path).is_file())
    .map(str::to_owned)
}
pub(crate) async fn ready(client: &reqwest::Client, url: &str, child: &mut Child) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        anyhow::ensure!(
            child.try_wait()?.is_none(),
            "fixture process exited before readiness; inspect server/driver log"
        );
        // Probes stay short so a hung fixture still fails within the readiness deadline.
        if client
            .get(url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .is_ok_and(|response| response.status().is_success())
        {
            return Ok(());
        }
        anyhow::ensure!(
            tokio::time::Instant::now() < deadline,
            "fixture readiness timed out: {url}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
