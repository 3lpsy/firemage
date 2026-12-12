#![allow(unsafe_code)]
use firemage_mount_types::{ConflictPolicy, Limits, MountDefinition, MountSource, Permissions};
use firemage_mount_worker::{WorkerConfig, WorkerHandle};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

fn main() -> io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--internal-mount-worker") {
        return firemage_mount_worker::run_inherited();
    }
    if unsafe { libc::geteuid() } == 0
        && std::env::args().nth(1).as_deref() != Some("--root-checked")
    {
        let private = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let executable = private.path().join("worker-example");
        std::fs::copy(std::env::current_exe()?, &executable)?;
        let result = std::process::Command::new(executable)
            .arg("--root-checked")
            .status()?;
        assert!(result.success());
        return Ok(());
    }
    let temp = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let source = temp.path().join("source");
    std::fs::create_dir(&source)?;
    std::fs::write(source.join("inside"), b"visible")?;
    let outside = temp.path().join("outside");
    std::fs::write(&outside, b"private")?;
    let root_launch = unsafe { libc::geteuid() } == 0;
    let uid = if root_launch {
        65534
    } else {
        unsafe { libc::geteuid() }
    };
    let gid = if root_launch {
        65534
    } else {
        unsafe { libc::getegid() }
    };
    if root_launch {
        use std::os::unix::ffi::OsStrExt;
        for path in [&source, &source.join("inside")] {
            let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
            if unsafe { libc::chown(path.as_ptr(), uid, gid) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    let stat = std::fs::metadata(&source)?;
    let definition = MountDefinition {
        include: firemage_mount_types::default_include_patterns(),
        name: "worker-security".into(),
        source: MountSource::Local {
            path: source.to_string_lossy().into(),
        },
        ignore: Vec::new(),
        conflict_policy: ConflictPolicy::HostWins,
        limits: Limits::default(),
        permissions: Permissions {
            uid: Some(uid),
            gid: Some(gid),
            ..Permissions::default()
        },
    };
    let mut worker = WorkerHandle::spawn(WorkerConfig {
        pending_ignores: Vec::new(),
        address_space_mib: firemage_mount_worker::DEFAULT_ADDRESS_SPACE_MIB,
        definition: definition.clone(),
        state_dir: temp.path().join("state"),
        local_root: Some(source.clone()),
        local_identity: Some((stat.dev(), stat.ino())),
    })?;
    assert!(worker.is_alive()?);
    let mut aliases = std::collections::BTreeSet::new();
    if root_launch {
        assert_eq!(std::fs::metadata(temp.path())?.mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(temp.path())?.uid(), 0);
        // Workers are children of the shared spawner thread, not of the main thread.
        let mut children = String::new();
        for task in std::fs::read_dir("/proc/self/task")? {
            if let Ok(list) = std::fs::read_to_string(task?.path().join("children")) {
                children.push_str(&list);
            }
        }
        assert!(!children.trim().is_empty());
        for child in children.split_whitespace() {
            let mounts = std::fs::read_to_string(format!("/proc/{child}/mountinfo"))?;
            for line in mounts.lines() {
                let path = line.split_whitespace().nth(4).unwrap_or_default();
                if path.starts_with("/tmp/firemage-mount-launch-") {
                    let parent = std::path::Path::new(path)
                        .parent()
                        .ok_or_else(|| io::Error::other("mount path needs a parent"))?;
                    aliases.insert(parent.to_owned());
                }
            }
            let status = std::fs::read_to_string(format!("/proc/{child}/status"))?;
            for (key, expected) in [("Uid:", uid), ("Gid:", gid)] {
                let line = status
                    .lines()
                    .find(|line| line.starts_with(key))
                    .ok_or_else(|| {
                        io::Error::other(format!("missing {key} in child process status"))
                    })?;
                assert!(
                    line.split_whitespace()
                        .skip(1)
                        .all(|value| value.parse::<u32>() == Ok(expected))
                );
            }
        }
        assert_eq!(aliases.len(), 1);
        for alias in &aliases {
            assert_eq!(std::fs::metadata(alias)?.mode() & 0o777, 0o711);
            assert_eq!(std::fs::metadata(alias)?.uid(), 0);
            assert_eq!(std::fs::metadata(alias.join("worker"))?.len(), 0);
            assert_eq!(std::fs::read_dir(alias.join("state"))?.count(), 0);
        }
    }
    assert_eq!(worker.status()?.revision, 0);
    assert!(
        WorkerHandle::spawn(WorkerConfig {
            pending_ignores: Vec::new(),
            address_space_mib: firemage_mount_worker::DEFAULT_ADDRESS_SPACE_MIB,
            definition,
            state_dir: temp.path().join("second-state"),
            local_root: Some(source),
            local_identity: Some((stat.dev(), stat.ino()))
        })
        .is_err()
    );
    let (client, server) = std::os::unix::net::UnixStream::pair()?;
    worker.serve_endpoint(server, "source".into(), 1)?;
    let mut remote = firemage_mount_protocol::RemoteEndpoint::connect(
        client,
        "source".into(),
        1,
        Limits::default(),
    )?;
    use firemage_mount_sync::Endpoint;
    let manifest = remote.scan()?;
    assert_eq!(manifest.len(), 1);
    let original =
        firemage_mount_types::RelativePath::new(b"inside".as_slice()).map_err(io::Error::other)?;
    let copied =
        firemage_mount_types::RelativePath::new(b"copied".as_slice()).map_err(io::Error::other)?;
    remote.apply(
        &copied,
        None,
        &manifest[&original],
        &mut b"visible".as_slice(),
    )?;
    assert_eq!(remote.scan()?.len(), 2);
    drop(worker);
    assert!(aliases.iter().all(|path| !path.exists()));
    assert_eq!(std::fs::read(outside)?, b"private");
    println!("mount worker entered namespaces and seccomp and answered control requests");
    Ok(())
}
