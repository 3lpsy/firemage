#![allow(unsafe_code)]
use crate::Runtime;
use anyhow::Context;
use firemage_wire::{IsolationMode, VmSpec};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::OpenOptionsExt,
    },
};

pub(super) fn cpu_quota(spec: &VmSpec) -> u64 {
    u64::from(
        spec.security
            .cpu_percent
            .unwrap_or(u32::from(spec.vcpus) * 100),
    ) * 1000
}

impl Runtime {
    pub(crate) async fn ensure_live_cpu(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.live_cpu_file(row, spec).await?;
        Ok(())
    }

    pub(crate) async fn apply_live_cpu(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let mut file = self.live_cpu_file(row, spec).await?;
        let expected = format!("{} 100000", cpu_quota(spec));
        file.write_all(expected.as_bytes())?;
        file.seek(SeekFrom::Start(0))?;
        let mut actual = String::new();
        file.take(128).read_to_string(&mut actual)?;
        anyhow::ensure!(
            actual.trim() == expected,
            "host CPU quota readback did not match"
        );
        ensure_process(row)?;
        Ok(())
    }

    // Pin the assigned cgroup and its quota file before writing, then recheck the VMM identity.
    async fn live_cpu_file(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<File> {
        firemage_wire::ensure_asset_id(&row.id)?;
        spec.security.validate(spec.vcpus)?;
        firemage_errors::ensure_valid!(
            spec.security.mode == IsolationMode::Jailed && spec.socket.is_none(),
            "live CPU limits require a managed jailer cgroup"
        );
        ensure_process(row)?;
        let (pid, start) = firemage_runtime_process::socket_identity(&row.socket).await?;
        anyhow::ensure!(
            Some(pid) == row.pid && Some(&start) == row.process_start.as_ref(),
            "Firecracker process identity changed"
        );
        self.ensure_jail_process(row, row.state != "ready").await?;
        let path = firemage_runtime_host_checks::ensure_trusted_path(&self.cgroup_path(&row.id))?;
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        let mut filesystem = std::mem::MaybeUninit::<libc::statfs>::uninit();
        anyhow::ensure!(
            unsafe { libc::fstatfs(directory.as_raw_fd(), filesystem.as_mut_ptr()) } == 0,
            "cannot inspect assigned cgroup"
        );
        anyhow::ensure!(
            unsafe { filesystem.assume_init() }.f_type == 0x63677270,
            "assigned CPU quota is not on cgroup v2"
        );
        let mut members = String::new();
        open_control(&directory, c"cgroup.procs", libc::O_RDONLY)?
            .take(64 * 1024)
            .read_to_string(&mut members)?;
        anyhow::ensure!(
            members
                .lines()
                .any(|value| value.parse::<i32>().ok() == Some(pid)),
            "Firecracker is outside its assigned cgroup"
        );
        let quota = open_control(&directory, c"cpu.max", libc::O_RDWR)?;
        ensure_process(row)?;
        Ok(quota)
    }
}

fn ensure_process(row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
    let pid = row
        .pid
        .context("live CPU limits require an assigned Firecracker process")?;
    let start = row
        .process_start
        .as_deref()
        .context("missing Firecracker process identity")?;
    anyhow::ensure!(
        firemage_runtime_process::is_alive(pid, start),
        "Firecracker process identity changed"
    );
    Ok(())
}

fn open_control(directory: &File, name: &std::ffi::CStr, flags: i32) -> anyhow::Result<File> {
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
