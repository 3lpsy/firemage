#![allow(unsafe_code)]
use std::io;

pub(crate) fn address_space_bytes(mib: u64) -> io::Result<u64> {
    if !(512..=65536).contains(&mib) {
        return Err(io::Error::other(
            "mount worker address-space limit must be 512..65536 MiB",
        ));
    }
    Ok(mib * 1024 * 1024)
}

pub(crate) fn confine() -> io::Result<()> {
    let mib = std::env::var("FIREMAGE_MOUNT_WORKER_ADDRESS_SPACE_MIB")
        .map_err(io::Error::other)?
        .parse()
        .map_err(io::Error::other)?;
    let address_space = address_space_bytes(mib)?;
    for (resource, value) in [
        (libc::RLIMIT_AS, address_space),
        (libc::RLIMIT_NOFILE, 128),
        (libc::RLIMIT_CORE, 0),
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
    let jump = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    #[cfg(target_arch = "x86_64")]
    let architecture = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    let architecture = 0xc00000b7;
    let mut filter = vec![
        jump(0x20, 0, 0, 4),
        jump(0x15, 1, 0, architecture),
        jump(0x06, 0, 0, libc::SECCOMP_RET_KILL_PROCESS),
        jump(0x20, 0, 0, 0),
    ];
    // clone3 arguments cannot be filtered; libc falls back to the inspected clone flags.
    filter.push(jump(0x15, 0, 1, libc::SYS_clone3 as u32));
    filter.push(jump(
        0x06,
        0,
        0,
        libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32,
    ));
    let allowed = [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_readv,
        libc::SYS_writev,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_newfstatat,
        libc::SYS_statx,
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
        libc::SYS_ioctl,
        libc::SYS_pread64,
        libc::SYS_pwrite64,
        libc::SYS_access,
        libc::SYS_openat,
        libc::SYS_openat2,
        libc::SYS_fcntl,
        libc::SYS_getdents64,
        libc::SYS_readlinkat,
        libc::SYS_mkdirat,
        libc::SYS_unlinkat,
        libc::SYS_renameat2,
        libc::SYS_renameat,
        libc::SYS_symlinkat,
        libc::SYS_linkat,
        libc::SYS_inotify_init1,
        libc::SYS_inotify_add_watch,
        libc::SYS_inotify_rm_watch,
        libc::SYS_fgetxattr,
        libc::SYS_fsetxattr,
        libc::SYS_fremovexattr,
        libc::SYS_fchmod,
        libc::SYS_fchown,
        libc::SYS_utimensat,
        libc::SYS_fsync,
        libc::SYS_fdatasync,
        libc::SYS_ftruncate,
        libc::SYS_recvmsg,
        libc::SYS_sendmsg,
        libc::SYS_recvfrom,
        libc::SYS_sendto,
        libc::SYS_shutdown,
        libc::SYS_setsockopt,
        libc::SYS_getsockopt,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_futex,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_getuid,
        libc::SYS_getgid,
        libc::SYS_geteuid,
        libc::SYS_getegid,
        libc::SYS_getrandom,
        libc::SYS_sched_yield,
        libc::SYS_set_robust_list,
        libc::SYS_set_tid_address,
        libc::SYS_rseq,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_ppoll,
        libc::SYS_prlimit64,
    ];
    for number in allowed {
        filter.push(jump(0x15, 0, 1, number as u32));
        filter.push(jump(0x06, 0, 0, libc::SECCOMP_RET_ALLOW));
    }
    #[cfg(target_arch = "x86_64")]
    for number in [
        libc::SYS_poll,
        libc::SYS_stat,
        libc::SYS_lstat,
        libc::SYS_readlink,
        libc::SYS_mkdir,
        libc::SYS_unlink,
        libc::SYS_rename,
    ] {
        filter.push(jump(0x15, 0, 1, number as u32));
        filter.push(jump(0x06, 0, 0, libc::SECCOMP_RET_ALLOW));
    }
    let required = libc::CLONE_VM | libc::CLONE_SIGHAND | libc::CLONE_THREAD;
    let permitted = required
        | libc::CLONE_FS
        | libc::CLONE_FILES
        | libc::CLONE_SYSVSEM
        | libc::CLONE_SETTLS
        | libc::CLONE_PARENT_SETTID
        | libc::CLONE_CHILD_SETTID
        | libc::CLONE_CHILD_CLEARTID
        | libc::CLONE_DETACHED;
    let denied = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    // Only same-process threads may inherit this filter; process and namespace creation stay denied.
    filter.extend([
        jump(0x15, 1, 0, libc::SYS_clone as u32),
        jump(0x06, 0, 0, denied),
        jump(0x20, 0, 0, 20),
        jump(0x15, 1, 0, 0),
        jump(0x06, 0, 0, denied),
        jump(0x20, 0, 0, 16),
        jump(0x54, 0, 0, required as u32),
        jump(0x15, 1, 0, required as u32),
        jump(0x06, 0, 0, denied),
        jump(0x20, 0, 0, 16),
        jump(0x54, 0, 0, !(permitted as u32)),
        jump(0x15, 1, 0, 0),
        jump(0x06, 0, 0, denied),
        jump(0x06, 0, 0, libc::SECCOMP_RET_ALLOW),
    ]);
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    if unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn ensure_isolated() -> io::Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other("mount worker retained root identity"));
    }
    let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if socket >= 0 {
        unsafe { libc::close(socket) };
        return Err(io::Error::other("mount worker retained network access"));
    }
    if unsafe { libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0) } >= 0 {
        unsafe { libc::_exit(1) };
    }
    if io::Error::last_os_error().raw_os_error() != Some(libc::EPERM) {
        return Err(io::Error::other(
            "mount worker process creation was not denied",
        ));
    }
    if unsafe { libc::setuid(0) } == 0 {
        return Err(io::Error::other(
            "mount worker retained privilege-changing access",
        ));
    }
    if std::fs::File::open("/etc/passwd").is_ok() {
        return Err(io::Error::other("mount worker can read host system files"));
    }
    for fd in [4, 5] {
        if unsafe { libc::fcntl(fd, libc::F_GETFD) } != -1 {
            return Err(io::Error::other("mount worker retained setup descriptors"));
        }
    }
    Ok(())
}
