#![allow(unsafe_code)]
use std::{
    fs::File,
    io::{Seek, Write},
    os::fd::FromRawFd,
};

pub(super) fn filter() -> anyhow::Result<File> {
    #[cfg(target_arch = "x86_64")]
    let architecture = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    let architecture = 0xc00000b7;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let architecture = 0;
    anyhow::ensure!(
        architecture != 0,
        "isolated extraction supports x86_64 and aarch64 hosts"
    );
    let jump = |code: u16, jt: u8, jf: u8, k: u32| libc::sock_filter { code, jt, jf, k };
    let ret = |k: u32| jump(0x06, 0, 0, k);
    // Process creation is refused, but threads are not: e2fsprogs 1.47 reads with a worker
    // thread and waits forever for it when clone fails. clone3 carries its flags in memory,
    // so it answers ENOSYS and glibc retries with clone, whose flags the filter can read.
    let processes = process_syscalls();
    let mut rules = vec![
        jump(0x20, 0, 0, 4),
        jump(0x15, 1, 0, architecture),
        ret(libc::SECCOMP_RET_KILL_PROCESS),
        jump(0x20, 0, 0, 0),
        jump(0x35, 0, 1, 0x40000000),
        ret(libc::SECCOMP_RET_KILL_PROCESS),
        jump(0x15, 0, 1, libc::SYS_clone3 as u32),
        ret(libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32),
        // Past the process rules and the allow: the clone flag check sits at the end.
        jump(
            0x15,
            1 + 2 * processes.len() as u8,
            0,
            libc::SYS_clone as u32,
        ),
    ];
    for syscall in processes {
        rules.push(jump(0x15, 0, 1, syscall));
        rules.push(ret(libc::SECCOMP_RET_ERRNO | libc::EPERM as u32));
    }
    rules.push(ret(libc::SECCOMP_RET_ALLOW));
    // Low word of args[0]: clone flags. A thread shares the address space; anything else is
    // a new process.
    rules.push(jump(0x20, 0, 0, 16));
    rules.push(jump(0x45, 0, 1, libc::CLONE_THREAD as u32));
    rules.push(ret(libc::SECCOMP_RET_ALLOW));
    rules.push(ret(libc::SECCOMP_RET_ERRNO | libc::EPERM as u32));
    let fd = unsafe { libc::memfd_create(c"firemage-extract-seccomp".as_ptr(), libc::MFD_CLOEXEC) };
    anyhow::ensure!(
        fd >= 0,
        "cannot create extraction seccomp filter: {}",
        std::io::Error::last_os_error()
    );
    let mut file = unsafe { File::from_raw_fd(fd) };
    let bytes = unsafe {
        std::slice::from_raw_parts(
            rules.as_ptr().cast::<u8>(),
            std::mem::size_of_val(rules.as_slice()),
        )
    };
    file.write_all(bytes)?;
    file.rewind()?;
    Ok(file)
}

/// Syscalls that only ever create a process; `clone` is judged by its flags instead.
fn process_syscalls() -> Vec<u32> {
    #[cfg(target_arch = "x86_64")]
    return vec![libc::SYS_fork as u32, libc::SYS_vfork as u32];
    #[cfg(not(target_arch = "x86_64"))]
    return vec![];
}

// Limits apply before bubblewrap starts; a filter, when present, must survive the exec.
pub(super) fn limits(filter: Option<i32>) -> std::io::Result<()> {
    for (resource, value) in [
        (libc::RLIMIT_CPU, 15),
        (libc::RLIMIT_AS, 512 * 1024 * 1024),
        (libc::RLIMIT_NOFILE, 64),
        (libc::RLIMIT_FSIZE, 0),
        (libc::RLIMIT_CORE, 0),
    ] {
        let limit = libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        };
        if unsafe { libc::setrlimit(resource, &limit) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if let Some(fd) = filter
        && unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } == -1
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
