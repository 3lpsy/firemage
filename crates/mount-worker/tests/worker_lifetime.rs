#![cfg(test)]

//! CORE-068: a worker spawned from a pooled blocking thread must outlive that thread.
#![allow(unsafe_code)]
use firemage_mount_types::{MountDefinition, MountSource, Permissions};
use firemage_mount_worker::{WorkerConfig, WorkerHandle};
use std::{
    io,
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--internal-mount-worker") {
        if let Err(error) = firemage_mount_worker::run_inherited() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    firemage_logging::init(firemage_logging::Profile::Command);
    let args = libtest_mimic::Arguments::from_args();
    // Hosts that cannot sandbox list the trial as ignored; elsewhere a launch error fails it.
    let usable = is_sandbox_usable();
    let tests = vec![
        libtest_mimic::Trial::test("worker_outlives_retired_blocking_thread", || {
            outlives_retired_thread().map_err(|error| error.to_string().into())
        })
        .with_ignored_flag(!usable),
        libtest_mimic::Trial::test("remote_definition_serves_its_authorized_local_root", || {
            serves_remote_root().map_err(|error| error.to_string().into())
        })
        .with_ignored_flag(!usable),
    ];
    libtest_mimic::run(&args, tests).exit();
}

/// True when bubblewrap accepts the worker's flags as the worker identity, and a root launch
/// holds the `CAP_SYS_ADMIN` its private bind aliases need.
fn is_sandbox_usable() -> bool {
    let is_root = unsafe { libc::geteuid() } == 0;
    let is_admin = std::fs::read_to_string("/proc/self/status").is_ok_and(|status| {
        status
            .lines()
            .find_map(|line| line.strip_prefix("CapEff:"))
            .and_then(|caps| u64::from_str_radix(caps.trim(), 16).ok())
            .is_some_and(|caps| caps & (1 << 21) != 0)
    });
    let mut probe = Command::new("/usr/bin/bwrap");
    probe
        .args([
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
            "--ro-bind",
            "/",
            "/",
            "--proc",
            "/proc",
            "--remount-ro",
            "/proc",
            "--remount-ro",
            "/",
            "--",
            "/bin/true",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if is_root {
        probe.uid(65534).gid(65534);
    }
    (!is_root || is_admin)
        && Path::new("/usr/bin/ldd").is_file()
        && probe.status().is_ok_and(|status| status.success())
}

// Mirrors the runtime: `spawn_blocking` launches the worker, then the pool retires that thread.
fn outlives_retired_thread() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    std::fs::create_dir(&source)?;
    let (uid, gid) = match unsafe { libc::geteuid() } {
        0 => (65534, 65534),
        uid => (uid, unsafe { libc::getegid() }),
    };
    if uid == 65534 {
        std::os::unix::fs::chown(&source, Some(uid), Some(gid))?;
    }
    let stat = std::fs::metadata(&source)?;
    let config = WorkerConfig {
        pending_ignores: Vec::new(),
        address_space_mib: firemage_mount_worker::DEFAULT_ADDRESS_SPACE_MIB,
        definition: MountDefinition {
            include: firemage_mount_types::default_include_patterns(),
            name: "lifetime".into(),
            source: MountSource::Local {
                path: source.to_string_lossy().into(),
            },
            ignore: Vec::new(),
            conflict_policy: Default::default(),
            limits: Default::default(),
            permissions: Permissions {
                uid: Some(uid),
                gid: Some(gid),
                ..Default::default()
            },
        },
        state_dir: temp.path().join("state"),
        local_root: Some(source),
        local_identity: Some((stat.dev(), stat.ino())),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_keep_alive(Duration::from_millis(20))
        .build()?;
    runtime.block_on(async {
        let (thread, spawned) = tokio::task::spawn_blocking(move || {
            (unsafe { libc::gettid() }, WorkerHandle::spawn(config))
        })
        .await?;
        let mut worker = spawned?;
        let task = format!("/proc/self/task/{thread}");
        let deadline = Instant::now() + Duration::from_secs(5);
        while Path::new(&task).exists() {
            assert!(Instant::now() < deadline, "blocking thread was not retired");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // The kernel signals as the thread exits; leave time for a killed worker to be reaped.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(worker.is_alive()?, "worker died with its spawning thread");
        assert_eq!(worker.status()?.revision, 0);
        Ok(())
    })
}

fn serves_remote_root() -> io::Result<()> {
    use firemage_mount_sync::Endpoint;
    use firemage_mount_types::{EntryKind, Limits, RelativePath, ScanIssueCode};
    use std::os::unix::{fs::symlink, net::UnixStream};

    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    std::fs::create_dir(&source)?;
    std::fs::write(source.join("inside"), b"client contents")?;
    let outside = temp.path().join("outside");
    std::fs::write(&outside, b"outside contents")?;
    symlink(source.join("inside"), source.join("absolute"))?;
    symlink(&outside, source.join("outside-link"))?;
    symlink("/source/inside", source.join("private-alias"))?;
    let (uid, gid) = match unsafe { libc::geteuid() } {
        0 => (65534, 65534),
        uid => (uid, unsafe { libc::getegid() }),
    };
    if unsafe { libc::geteuid() } == 0 {
        for path in [&source, &source.join("inside")] {
            std::os::unix::fs::chown(path, Some(uid), Some(gid))?;
        }
    }
    let stat = std::fs::metadata(&source)?;
    let mut worker = WorkerHandle::spawn(WorkerConfig {
        pending_ignores: Vec::new(),
        address_space_mib: firemage_mount_worker::DEFAULT_ADDRESS_SPACE_MIB,
        definition: MountDefinition {
            name: "remote-root".into(),
            source: MountSource::Remote {
                endpoint_id: "client".into(),
            },
            include: firemage_mount_types::default_include_patterns(),
            ignore: Vec::new(),
            conflict_policy: Default::default(),
            limits: Limits::default(),
            permissions: Permissions {
                uid: Some(uid),
                gid: Some(gid),
                ..Default::default()
            },
        },
        state_dir: temp.path().join("state"),
        local_root: Some(source.clone()),
        local_identity: Some((stat.dev(), stat.ino())),
    })?;
    assert!(worker.status()?.source_connected);
    let (client, server) = UnixStream::pair()?;
    worker.serve_endpoint(server, "client".into(), 1)?;
    let mut endpoint = firemage_mount_protocol::RemoteEndpoint::connect(
        client,
        "client".into(),
        1,
        Limits::default(),
    )?;
    let manifest = endpoint.scan()?;
    let path = |bytes: &[u8]| RelativePath::new(bytes).unwrap();
    assert_eq!(manifest.len(), 2);
    assert_eq!(
        manifest[&path(b"absolute")].kind,
        EntryKind::Symlink {
            target: b"inside".to_vec()
        }
    );
    for rejected in [b"outside-link".as_slice(), b"private-alias"] {
        assert!(!manifest.contains_key(&path(rejected)));
        assert!(
            endpoint.scan_issues().iter().any(
                |issue| issue.path == path(rejected) && issue.code == ScanIssueCode::UnsafeLink
            )
        );
    }
    let mut output = Vec::new();
    endpoint.read(&path(b"inside"), &manifest[&path(b"inside")], &mut output)?;
    assert_eq!(output, b"client contents");
    drop(endpoint);
    drop(worker);
    assert_eq!(
        std::fs::read_link(source.join("absolute"))?,
        source.join("inside")
    );
    assert_eq!(std::fs::read(source.join("inside"))?, b"client contents");
    assert_eq!(std::fs::read(outside)?, b"outside contents");
    Ok(())
}
