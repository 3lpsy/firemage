use std::{fs, io};

pub const STATE: &str = "/run/firemage-mounts";
pub const GROUP: &str = "/sys/fs/cgroup/firemage-workload";

/// `cgroup.procs` of the named-session group under the freezer, once initial sync is done.
pub fn session_group() -> io::Result<fs::File> {
    crate::ShutdownAdmission::open()?.ensure_running()?;
    if !std::path::Path::new(&format!("{STATE}/ready")).exists() {
        return Err(io::Error::other(
            "guest file sync is still starting; try the session again shortly",
        ));
    }
    let group = format!("{GROUP}/sessions");
    fs::create_dir_all(&group).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("create session freezer group: {error}"),
        )
    })?;
    fs::OpenOptions::new()
        .write(true)
        .open(format!("{group}/cgroup.procs"))
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("open session freezer membership: {error}"),
            )
        })
}
