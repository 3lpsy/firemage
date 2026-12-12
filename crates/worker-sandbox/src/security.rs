#![allow(unsafe_code)]
use std::io;
pub fn confine(max_connections: u32, memory_mib: u32) -> io::Result<()> {
    confine_inner(max_connections, memory_mib, false, None)
}
pub fn confine_private_bus(max_connections: u32, memory_mib: u32) -> io::Result<()> {
    confine_inner(max_connections, memory_mib, true, None)
}
pub fn confine_usbfs(device_fd: i32, memory_mib: u32) -> io::Result<()> {
    if device_fd < 4 {
        return Err(io::Error::other("invalid USBFS device descriptor"));
    }
    confine_inner(2, memory_mib, false, Some(device_fd))
}
fn confine_inner(
    max_connections: u32,
    memory_mib: u32,
    private_bus: bool,
    usbfs: Option<i32>,
) -> io::Result<()> {
    for (resource, value) in [
        (libc::RLIMIT_AS, u64::from(memory_mib) * 1024 * 1024),
        (libc::RLIMIT_NOFILE, u64::from(max_connections) * 3 + 32),
        (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_NPROC, 1),
    ] {
        let limit = libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        };
        if unsafe { libc::setrlimit(resource, &limit) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let instruction = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    #[cfg(target_arch = "x86_64")]
    let architecture = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    let architecture = 0xc00000b7;
    let mut filter = vec![
        instruction(0x20, 0, 0, 4),
        instruction(0x15, 1, 0, architecture),
        instruction(0x06, 0, 0, libc::SECCOMP_RET_KILL_PROCESS),
        instruction(0x20, 0, 0, 0),
    ];
    if private_bus {
        filter.extend([
            instruction(0x15, 0, 4, libc::SYS_socket as u32),
            instruction(0x20, 0, 0, 16),
            instruction(0x15, 0, 1, libc::AF_UNIX as u32),
            instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW),
            instruction(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
        ]);
        for number in [
            libc::SYS_connect,
            libc::SYS_sendmsg,
            libc::SYS_recvmsg,
            libc::SYS_wait4,
            libc::SYS_kill,
            libc::SYS_memfd_create,
        ] {
            filter.push(instruction(0x15, 0, 1, number as u32));
            filter.push(instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW));
        }
    }
    // Descriptor passing is limited to the inherited Unix control channel.
    for number in [libc::SYS_sendmsg, libc::SYS_recvmsg]
        .into_iter()
        .filter(|_| usbfs.is_none())
    {
        filter.extend([
            instruction(0x15, 0, 4, number as u32),
            instruction(0x20, 0, 0, 16),
            instruction(0x15, 0, 1, 3),
            instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW),
            instruction(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
        ]);
    }
    if let Some(fd) = usbfs {
        // USBFS commands apply only to the exact inherited device, never to a hub or arbitrary FD.
        let commands = [
            0x80085504, 0x80045505, 0x8038550a, 0x550b, 0x4008550d, 0x8004550f, 0x80045510, 0x5514,
            0x80045515,
        ];
        let start = filter.len();
        filter.extend([
            instruction(0x15, 0, 0, libc::SYS_ioctl as u32),
            instruction(0x20, 0, 0, 24),
            instruction(0x15, 0, 1, libc::FIONBIO as u32),
            instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW),
            instruction(0x20, 0, 0, 16),
            instruction(0x15, 1, 0, fd as u32),
            instruction(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
            instruction(0x20, 0, 0, 24),
        ]);
        for command in commands {
            filter.push(instruction(0x15, 0, 1, command));
            filter.push(instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW));
        }
        filter.push(instruction(
            0x06,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
        ));
        filter[start].jf = (filter.len() - start - 1) as u8;
    }
    filter.extend([
        instruction(0x15, 0, 4, libc::SYS_ioctl as u32),
        instruction(0x20, 0, 0, 24),
        instruction(0x15, 0, 1, libc::FIONBIO as u32),
        instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW),
        instruction(0x06, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
    ]);
    for number in [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_readv,
        libc::SYS_writev,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_lseek,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_fcntl,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_futex,
        libc::SYS_sched_yield,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_getuid,
        libc::SYS_getgid,
        libc::SYS_geteuid,
        libc::SYS_getegid,
        libc::SYS_getrandom,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_epoll_create1,
        libc::SYS_epoll_ctl,
        libc::SYS_epoll_pwait,
        libc::SYS_accept4,
        libc::SYS_getsockname,
        libc::SYS_getpeername,
        libc::SYS_getsockopt,
        libc::SYS_setsockopt,
        libc::SYS_shutdown,
        libc::SYS_recvfrom,
        libc::SYS_sendto,
        libc::SYS_ppoll,
    ] {
        filter.push(instruction(0x15, 0, 1, number as u32));
        filter.push(instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW));
    }
    #[cfg(target_arch = "x86_64")]
    for number in [libc::SYS_epoll_wait, libc::SYS_poll] {
        filter.push(instruction(0x15, 0, 1, number as u32));
        filter.push(instruction(0x06, 0, 0, libc::SECCOMP_RET_ALLOW));
    }
    filter.push(instruction(
        0x06,
        0,
        0,
        libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
    ));
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    if unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) } != 0 {
        return Err(io::Error::last_os_error());
    }
    ensure_isolated()
}
fn ensure_isolated() -> io::Result<()> {
    if unsafe { libc::geteuid() } == 0 || unsafe { libc::setuid(0) } == 0 {
        return Err(io::Error::other("protocol worker retained privilege"));
    }
    let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if socket >= 0 {
        unsafe { libc::close(socket) };
        return Err(io::Error::other(
            "protocol worker retained network creation",
        ));
    }
    if std::fs::File::open("/etc/passwd").is_ok() {
        return Err(io::Error::other(
            "protocol worker retained host filesystem access",
        ));
    }
    Ok(())
}
