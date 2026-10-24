use std::{
    fs, io,
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    process::Command,
    time::{Duration, Instant},
};

pub(super) const STATE: &str = "/run/firemage-mounts";
const GROUP: &str = "/sys/fs/cgroup/firemage-workload";

pub fn initialize() -> io::Result<()> {
    crate::control::ensure_root()?;
    crate::control::directory(STATE, true)?;
    let _ = fs::remove_file(format!("{STATE}/managed"));
    match fs::remove_file(format!("{STATE}/ready")) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    ensure_group()
}

fn ensure_group() -> io::Result<()> {
    let root = std::path::Path::new("/sys/fs/cgroup");
    let controllers = root.join("cgroup.controllers");
    if !controllers.exists() {
        fs::create_dir_all(root).map_err(|error| context("create cgroup mountpoint", error))?;
        if let Err(error) = mount_cgroup(root)
            && !controllers.exists()
        {
            return Err(context("mount cgroup v2 workload hierarchy", error));
        }
    }
    let group = root.join("firemage-workload");
    fs::create_dir_all(&group).map_err(|error| context("create workload freezer group", error))?;
    if !group.join("cgroup.freeze").exists() {
        return Err(io::Error::other("guest kernel lacks the cgroup v2 freezer"));
    }
    Ok(())
}

fn mount_cgroup(root: &std::path::Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let target = std::ffi::CString::new(root.as_os_str().as_bytes())?;
    if unsafe {
        libc::mount(
            c"none".as_ptr(),
            target.as_ptr(),
            c"cgroup2".as_ptr(),
            libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
            std::ptr::null(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn context(operation: &str, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{operation}: {error}"))
}

pub fn ready() -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(format!("{STATE}/ready"))?
        .sync_all()
}

pub fn is_frozen() -> io::Result<bool> {
    Ok(fs::read_to_string(format!("{GROUP}/cgroup.events"))?
        .lines()
        .any(|line| line == "frozen 1"))
}

pub fn freeze(frozen: bool) -> io::Result<()> {
    fs::write(
        format!("{GROUP}/cgroup.freeze"),
        if frozen { b"1" } else { b"0" },
    )?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let events = fs::read_to_string(format!("{GROUP}/cgroup.events"))?;
        if events
            .lines()
            .any(|line| line == if frozen { "frozen 1" } else { "frozen 0" })
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "workload freezer did not settle",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `cgroup.procs` of the named-session group under the freezer, once initial sync is done.
pub fn session_group() -> io::Result<fs::File> {
    super::shutdown_admission::Admission::open()?.ensure_running()?;
    if !std::path::Path::new(&format!("{STATE}/ready")).exists() {
        return Err(io::Error::other(
            "guest file sync is still starting; try the session again shortly",
        ));
    }
    let group = format!("{GROUP}/sessions");
    fs::create_dir_all(&group).map_err(|error| context("create session freezer group", error))?;
    fs::OpenOptions::new()
        .write(true)
        .open(format!("{group}/cgroup.procs"))
        .map_err(|error| context("open session freezer membership", error))
}

pub fn workload(args: Vec<String>) -> io::Result<()> {
    let executable = args
        .first()
        .ok_or_else(|| io::Error::other("--workload requires a command"))?;
    super::workload_signals::install()?;
    ensure_group()?;
    crate::control::directory(STATE, true)?;
    fs::write(format!("{STATE}/managed"), b"1")?;
    if !super::workload_signals::await_ready(|| {
        std::path::Path::new(&format!("{STATE}/ready")).exists()
    }) {
        super::workload_shutdown::terminate(|| Ok(()));
        super::workload_finish::finish(super::workload_wait::shutdown_status());
    }
    let mut command = Command::new(executable);
    command.args(&args[1..]);
    // The child joins before exec; descendants inherit the same freezer group.
    use std::os::fd::AsRawFd;
    let group = fs::OpenOptions::new()
        .write(true)
        .open(format!("{GROUP}/cgroup.procs"))
        .map_err(|error| context("open workload freezer membership", error))?;
    unsafe {
        command.pre_exec(move || {
            if super::workload_signals::requested().is_some() {
                return Err(io::Error::from_raw_os_error(libc::ESHUTDOWN));
            }
            if libc::write(group.as_raw_fd(), b"0".as_ptr().cast(), 1) != 1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let status = super::workload_wait::wait(&mut command)
        .map_err(|error| context("start mounted workload", error))?;
    super::workload_finish::finish(status)
}
