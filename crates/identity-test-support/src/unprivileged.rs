#![allow(unsafe_code)]
use anyhow::{Context, Result, ensure};
use std::{
    ffi::CStr,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub fn run(name: &str, fixture: fn() -> Result<()>) -> Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        return fixture();
    }
    let (uid, gid) = test_account()?;
    let directory = tempfile::Builder::new()
        .prefix("firemage-credential-fixture-")
        .tempdir()?;
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755))?;
    let executable = directory.path().join("fixture");
    std::fs::copy(std::env::current_exe()?, &executable)?;
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))?;
    let home = directory.path().join("home");
    std::fs::create_dir(&home)?;
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700))?;
    std::os::unix::fs::chown(&home, Some(uid), Some(gid))?;
    let mut command = Command::new(executable);
    command
        .args(["--exact", name, "--nocapture"])
        .current_dir(&home)
        .env("HOME", &home)
        .env("USER", "firemage-ci")
        .env("LOGNAME", "firemage-ci")
        .env("TMPDIR", &home)
        .stdin(Stdio::null())
        .process_group(0);
    unsafe {
        command.pre_exec(move || {
            if libc::setgroups(0, std::ptr::null()) != 0
                || libc::setgid(gid) != 0
                || libc::setuid(uid) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = FixtureProcess {
        child: command.spawn().context("start unprivileged fixture")?,
        running: true,
    };
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if child.is_exited()? {
            // Keep the leader's PID reserved until its remaining process group is stopped.
            unsafe { libc::kill(-(child.child.id() as i32), libc::SIGKILL) };
            let status = child.child.wait()?;
            child.running = false;
            ensure!(status.success(), "unprivileged fixture failed: {status}");
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "unprivileged fixture exceeded 90 seconds"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn test_account() -> Result<(u32, u32)> {
    let mut record = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut found = std::ptr::null_mut();
    let result = unsafe {
        libc::getpwnam_r(
            c"firemage-ci".as_ptr(),
            record.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    ensure!(
        result == 0 && !found.is_null(),
        "root protocol tests require firemage-ci; run bash ci/build/credential-test-tools.sh"
    );
    let record = unsafe { record.assume_init() };
    ensure!(
        record.pw_uid != 0 && record.pw_gid != 0,
        "test account must not be root"
    );
    ensure!(
        unsafe { CStr::from_ptr(record.pw_shell) }.to_bytes() == b"/bin/sh",
        "test account must use /bin/sh"
    );
    Ok((record.pw_uid, record.pw_gid))
}

struct FixtureProcess {
    child: Child,
    running: bool,
}

impl FixtureProcess {
    fn is_exited(&self) -> Result<bool> {
        let mut status = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                self.child.id(),
                status.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        ensure!(
            result == 0,
            "inspect fixture process: {}",
            std::io::Error::last_os_error()
        );
        Ok(unsafe { status.assume_init().si_pid() } != 0)
    }
}

impl Drop for FixtureProcess {
    fn drop(&mut self) {
        // Stop fixture descendants before removing their temporary executable and files.
        if self.running {
            unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL) };
            let _ = self.child.wait();
        }
    }
}
