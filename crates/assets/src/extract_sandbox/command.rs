#![allow(unsafe_code)]
use super::host;
use anyhow::Context;
use firemage_wire::ExtractionIsolation;
use std::{
    fs::File,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub(crate) struct Sandbox {
    pub command: Command,
    _filter: Option<File>,
}

pub(crate) async fn command(
    disk: &Path,
    guest_path: &str,
    isolation: ExtractionIsolation,
) -> anyhow::Result<Sandbox> {
    firemage_wire::ensure_guest_path(guest_path)?;
    command_request(disk, &format!("cat /{guest_path}"), isolation).await
}

/// One debugfs invocation of `request` against `disk`, confined per `isolation`.
pub(crate) async fn command_request(
    disk: &Path,
    request: &str,
    isolation: ExtractionIsolation,
) -> anyhow::Result<Sandbox> {
    let disk = std::fs::canonicalize(disk).context("opening guest disk for extraction")?;
    anyhow::ensure!(disk.is_file(), "guest disk must be a regular file");
    let (mut command, filter, image) = match isolation {
        ExtractionIsolation::None => {
            // Relative to its directory, so debugfs's diagnostics never name the host path.
            let (directory, name) = disk
                .parent()
                .zip(disk.file_name())
                .context("guest disk has no file name")?;
            let mut command = host_debugfs();
            command.current_dir(directory);
            (command, None, Path::new(".").join(name))
        }
        level => {
            let executable =
                host::executable(&["/usr/sbin/debugfs", "/sbin/debugfs", "/usr/bin/debugfs"])?;
            let bwrap = host::executable(&["/usr/bin/bwrap", "/bin/bwrap"])?;
            let dependencies = host::dependencies(&executable).await?;
            let filter = level.is_full().then(super::security::filter).transpose()?;
            let fd = filter.as_ref().map(AsRawFd::as_raw_fd);
            (
                build(&bwrap, &executable, &dependencies, &disk, fd),
                filter,
                PathBuf::from("/input/rootfs.ext4"),
            )
        }
    };
    // Catastrophic mode skips the allocation bitmaps, which a read never needs. Loading them
    // starts a thread per host CPU, and on a many-core host those stacks and arenas pass the
    // sandbox's address-space limit before `stat` runs.
    command.arg("-c").arg("-R").arg(request).arg(image);
    Ok(Sandbox {
        command,
        _filter: filter,
    })
}

/// `none`: the host parser as trusted mode once ran it, with a fixed search path and no
/// ownership checks, namespaces, rlimits or filter. Reads stay bounded by the caller.
fn host_debugfs() -> Command {
    let mut command = Command::new("debugfs");
    command
        .env_clear()
        .env("PATH", "/usr/sbin:/sbin:/usr/bin:/bin")
        .env("LC_ALL", "C");
    command
}

pub(super) fn build(
    bwrap: &Path,
    executable: &Path,
    dependencies: &[PathBuf],
    disk: &Path,
    filter: Option<i32>,
) -> Command {
    let mut command = Command::new(bwrap);
    command.env_clear().args([
        "--unshare-user",
        "--unshare-pid",
        "--unshare-net",
        "--unshare-ipc",
        "--unshare-uts",
        "--unshare-cgroup",
        "--uid",
        "65534",
        "--gid",
        "65534",
        "--cap-drop",
        "ALL",
        "--disable-userns",
        "--new-session",
        "--die-with-parent",
        "--clearenv",
        "--setenv",
        "LC_ALL",
        "C",
        "--chdir",
        "/",
    ]);
    command.arg("--ro-bind").arg(executable).arg("/debugfs");
    for dependency in dependencies {
        command.arg("--ro-bind").arg(dependency).arg(dependency);
    }
    command.arg("--ro-bind").arg(disk).arg("/input/rootfs.ext4");
    command.args(["--remount-ro", "/"]);
    if let Some(fd) = filter {
        command.args(["--seccomp", &fd.to_string()]);
    }
    command.args(["--", "/debugfs"]);
    unsafe {
        command.pre_exec(move || super::security::limits(filter));
    }
    command
}
