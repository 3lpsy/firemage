use crate::{WorkerProcess, WorkerProgram};
use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{net::UnixDatagram, process::CommandExt},
    },
    process::{Command, Stdio},
};

pub fn launch(
    config: &crate::LaunchConfig,
    channel: &UnixDatagram,
    listener: Option<&std::net::TcpListener>,
) -> io::Result<WorkerProcess> {
    launch_inner(config, channel, listener, None)
}

pub fn launch_private_bus(
    config: &crate::LaunchConfig,
    channel: &UnixDatagram,
    bus_config: &str,
) -> io::Result<WorkerProcess> {
    let bus = crate::private_bus::PrivateBus::prepare(bus_config, config.uid, config.gid)?;
    launch_inner(config, channel, None, Some(bus))
}

fn launch_inner(
    config: &crate::LaunchConfig,
    channel: &UnixDatagram,
    listener: Option<&std::net::TcpListener>,
    bus: Option<crate::private_bus::PrivateBus>,
) -> io::Result<WorkerProcess> {
    if config.uid == 0 || config.gid == 0 {
        return Err(io::Error::other(
            "protocol worker requires a non-root identity",
        ));
    }
    let cgroup_fd = config.cgroup_fd;
    let executable = std::env::current_exe()?;
    let file = std::fs::File::open(&executable)?;
    let mut libraries = crate::libraries::resolve(&executable)?;
    let ssh = if matches!(config.program, WorkerProgram::IdentitySsh) {
        Some(crate::ssh_backend::SshBackend::prepare(
            config.uid, config.gid,
        )?)
    } else {
        None
    };
    let mut command = Command::new("/usr/bin/bwrap");
    command.env_clear().args([
        "--unshare-user",
        "--unshare-pid",
        "--unshare-net",
        "--unshare-ipc",
        "--unshare-uts",
        "--unshare-cgroup",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--clearenv",
        "--chdir",
        "/",
    ]);
    let (name, directives) = firemage_logging::worker_env();
    command.args(["--setenv", name, &directives]);
    // Copy from a pinned descriptor so a root-owned installation needs no searchable parent paths.
    command.args(["--perms", "0555", "--ro-bind-data", "5", "/worker"]);
    if let Some(bus) = &bus {
        libraries.extend(bus.libraries.iter().cloned());
        command.args(["--dev-bind", "/dev/null", "/dev/null"]);
        command.args([
            "--perms",
            "0400",
            "--ro-bind-data",
            "6",
            "/bus.conf",
            "--perms",
            "0555",
            "--ro-bind-data",
            "7",
            "/dbus-daemon",
            "--perms",
            "0444",
            "--ro-bind-data",
            "8",
            "/etc/passwd",
            "--ro-bind-data",
            "9",
            "/etc/group",
            "--perms",
            "0700",
            "--tmpfs",
            "/bus",
        ]);
    }
    if let Some(ssh) = &ssh {
        libraries.extend(ssh.libraries.iter().cloned());
        command.args([
            "--dev-bind",
            "/dev/null",
            "/dev/null",
            "--perms",
            "0555",
            "--ro-bind-data",
            "6",
            "/ssh-agent",
            "--perms",
            "0444",
            "--ro-bind-data",
            "7",
            "/etc/passwd",
            "--ro-bind-data",
            "8",
            "/etc/group",
            "--perms",
            "0700",
            "--tmpfs",
            "/agent",
        ]);
    }
    let mut library_files = Vec::new();
    for library in libraries {
        if !["/lib/", "/lib64/", "/usr/lib/", "/usr/lib64/"]
            .iter()
            .any(|p| library.starts_with(p))
        {
            return Err(io::Error::other(
                "protocol library outside system directories",
            ));
        }
        let file = std::fs::File::open(&library)?;
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 || !metadata.is_file() {
            return Err(io::Error::other(
                "protocol library must be a root-owned regular file",
            ));
        }
        if library_files.len() >= 128 {
            return Err(io::Error::other("too many protocol libraries"));
        }
        let descriptor = 10 + library_files.len();
        command.args([
            "--perms",
            "0555",
            "--ro-bind-data",
            &descriptor.to_string(),
            &library,
        ]);
        library_files.push(file);
    }
    command.args([
        "--remount-ro",
        "/",
        "--",
        "/worker",
        match config.program {
            WorkerProgram::ServiceMap => "--internal-svcmap-worker",
            WorkerProgram::Hardware => "--internal-hardware-worker",
            WorkerProgram::Usbfs => "--internal-usbfs-adapter",
            WorkerProgram::IdentityImport => "--internal-identity-import-worker",
            WorkerProgram::IdentitySsh => "--internal-identity-ssh-worker",
            WorkerProgram::IdentityTls => "--internal-identity-tls-worker",
        },
    ]);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    let duplicate = |fd| -> io::Result<OwnedFd> {
        let result = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 256) };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { OwnedFd::from_raw_fd(result) })
        }
    };
    let control = duplicate(channel.as_raw_fd())?;
    let executable = duplicate(file.as_raw_fd())?;
    let listen = listener.map(|v| duplicate(v.as_raw_fd())).transpose()?;
    let bus_fds = bus
        .as_ref()
        .map(|bus| {
            Ok::<_, io::Error>([
                duplicate(bus.config.as_raw_fd())?,
                duplicate(bus.daemon.as_raw_fd())?,
                duplicate(bus.passwd.as_raw_fd())?,
                duplicate(bus.group.as_raw_fd())?,
            ])
        })
        .transpose()?;
    let ssh_fds = ssh
        .as_ref()
        .map(|ssh| {
            Ok::<_, io::Error>([
                duplicate(ssh.executable.as_raw_fd())?,
                duplicate(ssh.passwd.as_raw_fd())?,
                duplicate(ssh.group.as_raw_fd())?,
            ])
        })
        .transpose()?;
    let library_fds = library_files
        .iter()
        .map(|file| duplicate(file.as_raw_fd()))
        .collect::<io::Result<Vec<_>>>()?;
    let uid = config.uid;
    let gid = config.gid;
    unsafe {
        command.pre_exec(move || {
            if let Some(fd) = cgroup_fd {
                let mut digits = [0u8; 20];
                let mut value = libc::getpid() as u32;
                let mut offset = digits.len();
                loop {
                    offset -= 1;
                    digits[offset] = b'0' + (value % 10) as u8;
                    value /= 10;
                    if value == 0 {
                        break;
                    }
                }
                if libc::write(fd, digits[offset..].as_ptr().cast(), digits.len() - offset)
                    != (digits.len() - offset) as isize
                {
                    return Err(io::Error::last_os_error());
                }
            }

            for (fd, target) in [(control.as_raw_fd(), 3), (executable.as_raw_fd(), 5)] {
                if libc::dup2(fd, target) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if let Some(listen) = &listen {
                if libc::dup2(listen.as_raw_fd(), 4) < 0 {
                    return Err(io::Error::last_os_error());
                }
            } else {
                libc::close(4);
            }
            if let Some(descriptors) = &bus_fds {
                for (offset, descriptor) in descriptors.iter().enumerate() {
                    if libc::dup2(descriptor.as_raw_fd(), 6 + offset as i32) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            if let Some(descriptors) = &ssh_fds {
                for (offset, descriptor) in descriptors.iter().enumerate() {
                    if libc::dup2(descriptor.as_raw_fd(), 6 + offset as i32) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            for (offset, descriptor) in library_fds.iter().enumerate() {
                if libc::dup2(descriptor.as_raw_fd(), 10 + offset as i32) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::geteuid() == 0 {
                if libc::setgroups(0, std::ptr::null()) != 0
                    || libc::setresgid(gid, gid, gid) != 0
                    || libc::setresuid(uid, uid, uid) != 0
                {
                    return Err(io::Error::last_os_error());
                }
            } else if libc::geteuid() != uid || libc::getegid() != gid {
                return Err(io::Error::other(
                    "protocol worker identity differs from current user",
                ));
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(
                    libc::SYS_close_range,
                    if !library_fds.is_empty() {
                        10u32 + library_fds.len() as u32
                    } else if bus_fds.is_some() {
                        10u32
                    } else if ssh_fds.is_some() {
                        9u32
                    } else {
                        6u32
                    },
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let (child, relay) = firemage_logging::spawn_relayed(
        command,
        config.label.clone(),
        crate::spawn_die_with_parent,
    )?;
    Ok(WorkerProcess {
        child,
        relay: Some(relay),
    })
}
