#![allow(unsafe_code)]
use crate::control::{Command as WorkerCommand, Reply};
use crate::{WorkerConfig, WorkerHandle};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::{fs::OpenOptionsExt, net::UnixDatagram, process::CommandExt};
use std::process::{Command, Stdio};
use std::time::Duration;

pub(crate) fn spawn(
    config: WorkerConfig,
    control: crate::LaunchControl,
    audit: std::time::Duration,
) -> io::Result<WorkerHandle> {
    control.ensure_active()?;
    crate::security::address_space_bytes(config.address_space_mib)?;
    config.definition.ensure_valid().map_err(io::Error::other)?;
    std::fs::create_dir_all(&config.state_dir)?;
    let uid = config
        .definition
        .permissions
        .uid
        .unwrap_or_else(|| unsafe { libc::geteuid() });
    let gid = config
        .definition
        .permissions
        .gid
        .unwrap_or_else(|| unsafe { libc::getegid() });
    if uid == 0 || gid == 0 {
        return Err(io::Error::other(
            "mount worker requires an explicitly granted non-root user identity",
        ));
    }
    let state = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&config.state_dir)?;
    if unsafe { libc::geteuid() } == 0 && unsafe { libc::fchown(state.as_raw_fd(), uid, gid) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fchmod(state.as_raw_fd(), 0o700) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (root, local_root) = config
        .local_root
        .as_deref()
        .map(|path| crate::local_root::open(path, config.local_identity))
        .transpose()?
        .map_or((None, None), |(file, spelling)| {
            (Some(file), Some(spelling))
        });
    let (parent, child) = UnixDatagram::pair()?;
    parent.set_read_timeout(Some(Duration::from_millis(100)))?;
    let executable = std::env::current_exe()?;
    let executable_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&executable)?;
    let aliases = crate::launch_aliases::LaunchAliases::prepare(root.is_some())?;
    let output = Command::new("/usr/bin/ldd")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .arg(&executable)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            "cannot resolve mount worker runtime libraries",
        ));
    }
    let libraries: BTreeSet<_> = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter(|word| word.starts_with('/'))
        .map(str::to_owned)
        .collect();
    let log_env = firemage_logging::worker_env();
    let mut command = sandbox_command();
    command
        .args(["--setenv", log_env.0, &log_env.1])
        .args([
            "--setenv",
            "FIREMAGE_MOUNT_WORKER_ADDRESS_SPACE_MIB",
            &config.address_space_mib.to_string(),
        ])
        .arg("--ro-bind")
        .arg(aliases.as_ref().map_or(executable, |aliases| {
            aliases.directory.path().join("worker")
        }))
        .arg("/worker");
    for library in libraries {
        if !["/lib/", "/lib64/", "/usr/lib/", "/usr/lib64/"]
            .iter()
            .any(|prefix| library.starts_with(prefix))
        {
            return Err(io::Error::other(
                "mount worker library outside system directories",
            ));
        }
        command.args(["--ro-bind", &library, &library]);
    }
    command.args(["--bind-fd", "4", "/state"]);
    if root.is_some() {
        command.args(["--bind-fd", "5", "/source"]);
    }
    command.args([
        "--remount-ro",
        "/",
        "--",
        "/worker",
        "--internal-mount-worker",
    ]);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    let duplicate = |fd| -> io::Result<OwnedFd> {
        let fd = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        }
    };
    let childfd = duplicate(child.as_raw_fd())?;
    let statefd = duplicate(state.as_raw_fd())?;
    let rootfd = duplicate(root.as_ref().map_or(state.as_raw_fd(), AsRawFd::as_raw_fd))?;
    let executablefd = duplicate(executable_file.as_raw_fd())?;
    let alias_paths = aliases.as_ref().map(|aliases| aliases.paths.clone());
    unsafe {
        command.pre_exec(move || {
            for (source, target) in [
                (childfd.as_raw_fd(), 3),
                (statefd.as_raw_fd(), 4),
                (rootfd.as_raw_fd(), 5),
                (executablefd.as_raw_fd(), 6),
            ] {
                if libc::dup2(source, target) < 0 {
                    return Err(crate::launch_aliases::failure(
                        b"mount worker: duplicate setup descriptor failed\n",
                    ));
                }
            }
            if libc::geteuid() == 0 {
                if let Some(paths) = &alias_paths {
                    crate::launch_aliases::enter(paths)?;
                }
                if libc::setgroups(0, std::ptr::null()) != 0 {
                    return Err(crate::launch_aliases::failure(
                        b"mount worker: clear supplementary groups failed\n",
                    ));
                }
                if libc::setgid(gid) != 0 {
                    return Err(crate::launch_aliases::failure(
                        b"mount worker: drop host gid failed\n",
                    ));
                }
                if libc::setuid(uid) != 0 {
                    return Err(crate::launch_aliases::failure(
                        b"mount worker: drop host uid failed\n",
                    ));
                }
            } else if libc::geteuid() != uid || libc::getegid() != gid {
                return Err(io::Error::other(
                    "mount worker identity differs from current user",
                ));
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(crate::launch_aliases::failure(
                    b"mount worker: set no-new-privileges failed\n",
                ));
            }
            if libc::syscall(
                libc::SYS_close_range,
                6u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
            {
                return Err(crate::launch_aliases::failure(
                    b"mount worker: mark unrelated descriptors close-on-exec failed\n",
                ));
            }
            Ok(())
        });
    }
    // The state directory is named after the mount.
    let label = firemage_logging::WorkerLabel {
        kind: "mount",
        id: config
            .state_dir
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
    };
    control.ensure_active()?;
    let (process, relay) = firemage_logging::spawn_relayed(
        command,
        label,
        firemage_worker_sandbox::spawn_die_with_parent,
    )?;
    let mut handle = WorkerHandle {
        socket: parent,
        process,
        relay,
        exit: None,
        writer: None,
        source_lock: root,
        launch_aliases: aliases.map(|aliases| aliases.directory),
        client_socket: None,
        operation_timeout: config
            .definition
            .limits
            .operation_timeout()
            .saturating_mul(2),
    };
    match handle.request(
        WorkerCommand::Initialize {
            definition: Box::new(config.definition),
            pending_ignores: config.pending_ignores,
            local_root,
            audit_seconds: audit.as_secs(),
        },
        None,
        control.deadline(),
        Some(&control),
    )? {
        Reply::Done => Ok(handle),
        _ => Err(io::Error::other("invalid mount worker initialization")),
    }
}

// The proc mount sees only the worker PID namespace and stays read-only.
pub(crate) fn sandbox_command() -> Command {
    let mut command = Command::new("/usr/bin/bwrap");
    command.env_clear().args([
        "--unshare-user",
        "--unshare-pid",
        "--unshare-net",
        "--unshare-ipc",
        "--unshare-uts",
        "--unshare-cgroup",
        "--proc",
        "/proc",
        "--remount-ro",
        "/proc",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--clearenv",
        "--chdir",
        "/",
    ]);
    command
}
