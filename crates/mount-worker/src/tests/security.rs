#![allow(unsafe_code)]
use std::{
    fs::File,
    io::{self, Write},
    os::fd::AsRawFd,
    path::Path,
    process::{Child, Command, ExitStatus},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const CHILD_ROOT: &str = "FIREMAGE_MOUNT_FSYNC_POLICY_CHILD";
const TEST: &str = "tests::security::scoped_fsync_helper_inherits_worker_policy";
const RECEIPT: &[u8] = b"three scoped helpers joined under worker policy\n";
const FILES: [&str; 4] = ["caller", "helper-0", "helper-1", "helper-2"];

// Confine only a fresh subprocess; the other unit tests keep their original policy and limits.
#[test]
fn scoped_fsync_helper_inherits_worker_policy() {
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        confined_helper(Path::new(&root)).unwrap();
        std::process::exit(0);
    }
    let root = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
        .env(CHILD_ROOT, root.path())
        .env("FIREMAGE_MOUNT_WORKER_ADDRESS_SPACE_MIB", "512")
        .spawn()
        .unwrap();
    let status = match wait_for_exit(&mut child, Duration::from_secs(10)) {
        Ok(Some(status)) => status,
        result => {
            let _ = child.kill();
            if !matches!(
                wait_for_exit(&mut child, Duration::from_secs(5)),
                Ok(Some(_))
            ) {
                let retained = root.keep();
                panic!(
                    "confined fsync probe could not be reaped; retained {}: {result:?}",
                    retained.display()
                );
            }
            panic!("confined fsync probe did not finish: {result:?}");
        }
    };
    assert!(status.success(), "confined fsync probe failed: {status}");
    assert_eq!(std::fs::read(root.path().join("receipt")).unwrap(), RECEIPT);
    for name in FILES {
        assert_eq!(std::fs::read(root.path().join(name)).unwrap(), b"payload");
    }
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn confined_helper(root: &Path) -> io::Result<()> {
    let mut files = FILES
        .map(|name| File::create(root.join(name)))
        .into_iter()
        .collect::<io::Result<Vec<_>>>()?;
    let mut receipt = File::create(root.join("receipt"))?;
    for file in &mut files {
        file.write_all(b"payload")?;
    }
    if unsafe { libc::geteuid() } == 0 {
        for file in files.iter().chain(std::iter::once(&receipt)) {
            assert_eq!(unsafe { libc::fchown(file.as_raw_fd(), 65534, 65534) }, 0);
        }
        assert_eq!(unsafe { libc::setgroups(0, std::ptr::null()) }, 0);
        assert_eq!(unsafe { libc::setgid(65534) }, 0);
        assert_eq!(unsafe { libc::setuid(65534) }, 0);
    }
    crate::security::confine()?;
    assert_ne!(unsafe { libc::geteuid() }, 0);
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    assert_eq!(
        unsafe { libc::prlimit(0, libc::RLIMIT_NOFILE, std::ptr::null(), &mut limit,) },
        0
    );
    assert_eq!((limit.rlim_cur, limit.rlim_max), (128, 128));
    let caller_tid = unsafe { libc::gettid() };
    let start = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let mut tasks = Vec::with_capacity(3);
        for helper in &files[1..] {
            let start = &start;
            tasks.push(
                std::thread::Builder::new()
                    .stack_size(256 * 1024)
                    .spawn_scoped(scope, move || -> io::Result<i32> {
                        let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
                        if socket >= 0 {
                            unsafe { libc::close(socket) };
                            panic!("helper did not inherit the worker syscall filter");
                        }
                        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
                        let deadline = Instant::now() + Duration::from_secs(3);
                        while !start.load(Ordering::Acquire) {
                            if Instant::now() >= deadline {
                                return Err(io::Error::other(
                                    "confined helpers were not all admitted",
                                ));
                            }
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        helper.sync_all()?;
                        Ok(unsafe { libc::gettid() })
                    })
                    .expect(
                        "worker policy must permit all three scoped fsync helpers; no fallback",
                    ),
            );
        }
        start.store(true, Ordering::Release);
        let caller_result = files[0].sync_all();
        let results: Vec<_> = tasks.into_iter().map(|task| task.join()).collect();
        caller_result?;
        let mut tids = std::collections::BTreeSet::from([caller_tid]);
        for result in results {
            assert!(tids.insert(result.expect("confined fsync helper panicked")?));
        }
        assert_eq!(tids.len(), 4);
        Ok::<(), io::Error>(())
    })?;
    receipt.write_all(RECEIPT)?;
    receipt.sync_all()
}
