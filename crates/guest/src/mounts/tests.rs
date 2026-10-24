use super::*;
use crate::mounts::{endpoint::Fenced, registry::Binding};
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::Limits;
use firemage_mount_types::{AttachmentDefinition, Direction, GuestAttachmentConfig, Permissions};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

#[test]
fn replaced_session_cannot_read_delete_or_batch_create_files() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("file"), "current").unwrap();
    let definition = GuestAttachmentConfig {
        include: firemage_mount_types::default_include_patterns(),
        attachment: AttachmentDefinition {
            mount_id: "mount".into(),
            guest_path: directory.path().to_str().unwrap().into(),
            direction: Direction::Bidirectional,
            read_only: false,
            startup: Default::default(),
            permissions: Permissions::default(),
        },
        limits: Limits::default(),
        ignore: Vec::new(),
    };
    let binding = Arc::new(Binding {
        definition,
        generation: 1,
        directory: std::fs::File::open(directory.path()).unwrap(),
        active: AtomicBool::new(true),
        epoch: AtomicU64::new(7),
        gate: Mutex::new(()),
        failure: Mutex::new(None),
        flush: Default::default(),
    });
    let mut old = Fenced {
        run: None,
        binding: binding.clone(),
        epoch: 7,
        endpoint: FilesystemEndpoint::open(
            directory.path(),
            Limits::default(),
            Permissions::default(),
        )
        .unwrap(),
    };
    let manifest = old.scan().unwrap();
    let (path, entry) = manifest.first_key_value().unwrap();
    binding.epoch.store(8, Ordering::Release);
    assert!(old.read(path, entry, &mut Vec::new()).is_err());
    assert!(old.remove(path, entry).is_err());
    let batch: Vec<_> = ["one", "two"]
        .into_iter()
        .map(|name| firemage_mount_sync::BatchEntry {
            path: firemage_mount_types::RelativePath::new(name.as_bytes()).unwrap(),
            desired: entry.clone(),
        })
        .collect();
    assert!(old.apply_batch(&batch, &mut UnreadBatch).is_err());
    assert!(!directory.path().join("one").exists());
    assert_eq!(
        std::fs::read_to_string(directory.path().join("file")).unwrap(),
        "current"
    );
    let mut current = Fenced {
        run: None,
        binding,
        epoch: 8,
        endpoint: FilesystemEndpoint::open(
            directory.path(),
            Limits::default(),
            Permissions::default(),
        )
        .unwrap(),
    };
    assert_eq!(current.scan().unwrap(), manifest);
    current.binding.active.store(false, Ordering::Release);
    assert!(current.apply_batch(&batch, &mut UnreadBatch).is_err());
}

#[test]
fn changing_one_binding_keeps_other_stream_and_revokes_removed_stream() {
    let directory = tempfile::tempdir().unwrap();
    let registry = Registry::new();
    let config = |id: &str| firemage_guest_control_protocol::Binding {
        generation: 1,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: AttachmentDefinition {
                mount_id: id.into(),
                guest_path: directory.path().join(id).to_str().unwrap().into(),
                direction: Direction::Bidirectional,
                read_only: false,
                startup: Default::default(),
                permissions: Permissions::default(),
            },
            limits: Limits::default(),
            ignore: vec![],
        },
    };
    let one = config("one");
    let two = config("two");
    registry.replace(vec![one.clone(), two]).unwrap();
    let old_one = registry.get("one").unwrap();
    let old_two = registry.get("two").unwrap();
    old_one.epoch.store(5, Ordering::Release);
    old_two.epoch.store(7, Ordering::Release);
    let mut endpoint = Fenced {
        run: None,
        binding: old_two.clone(),
        epoch: 7,
        endpoint: old_two.endpoint().unwrap(),
    };
    registry.replace(vec![one]).unwrap();
    assert!(Arc::ptr_eq(&old_one, &registry.get("one").unwrap()));
    assert_eq!(old_one.epoch.load(Ordering::Acquire), 5);
    assert!(endpoint.scan().is_err());
    assert!(!old_two.active.load(Ordering::Acquire));
}

#[test]
fn guest_scans_report_session_sockets_as_skipped() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    let registry = Registry::new();
    registry
        .replace(vec![firemage_guest_control_protocol::Binding {
            generation: 1,
            config: GuestAttachmentConfig {
                include: firemage_mount_types::default_include_patterns(),
                attachment: AttachmentDefinition {
                    mount_id: "home".into(),
                    guest_path: home.to_str().unwrap().into(),
                    direction: Direction::Bidirectional,
                    read_only: false,
                    startup: Default::default(),
                    permissions: Permissions::default(),
                },
                limits: Limits::default(),
                ignore: vec![],
            },
        }])
        .unwrap();
    std::fs::write(home.join(".profile"), b"profile").unwrap();
    let _agent = std::os::unix::net::UnixListener::bind(home.join("agent.sock")).unwrap();
    let binding = registry.get("home").unwrap();
    binding.epoch.store(3, Ordering::Release);
    let mut endpoint = Fenced {
        run: None,
        binding: binding.clone(),
        epoch: 3,
        endpoint: binding.endpoint().unwrap(),
    };
    assert_eq!(endpoint.scan().unwrap().len(), 1);
    let socket = firemage_mount_types::RelativePath::new(b"agent.sock".to_vec()).unwrap();
    assert_eq!(endpoint.skipped(), [socket]);
}

#[test]
fn pinned_guest_root_survives_ancestor_replacement_without_following_symlink() {
    use std::os::unix::fs::symlink;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("parent/mount");
    let root = crate::control::directory(path.to_str().unwrap(), false).unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::rename(
        directory.path().join("parent"),
        directory.path().join("original"),
    )
    .unwrap();
    symlink(outside.path(), directory.path().join("parent")).unwrap();
    assert!(crate::control::directory(path.to_str().unwrap(), false).is_err());
    let mut endpoint =
        FilesystemEndpoint::from_directory(root.into(), Limits::default(), Permissions::default())
            .unwrap();
    assert!(endpoint.scan().unwrap().is_empty());
    assert!(!outside.path().join("mount").exists());
}

#[test]
fn init_wait_reaps_adopted_jobs_without_stealing_workload_status() {
    const CHILD: &str = "FIREMAGE_REAPER_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "mounts::tests::init_wait_reaps_adopted_jobs_without_stealing_workload_status",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    if std::env::var(CHILD).as_deref() == Ok("pid1") {
        assert_eq!(std::process::id(), 1);
    }
    // This isolated process adopts orphans like PID 1, without changing the test runner.
    assert_eq!(
        unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) },
        0
    );
    for signaled in [false, true] {
        check_init_wait(signaled);
    }
    if std::process::id() != 1 {
        let mut sibling = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 19"])
            .spawn()
            .unwrap();
        let status = super::workload_wait::wait(
            std::process::Command::new("/bin/sh").args(["-c", "sleep .05; exit 31"]),
        )
        .unwrap();
        assert_eq!(status.code(), Some(31));
        assert_eq!(
            sibling.wait().unwrap().code(),
            Some(19),
            "non-init supervisor consumed another child's status"
        );
    }
}

fn eventually(mut check: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        if check() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    check()
}

fn check_init_wait(signaled: bool) {
    use std::{
        os::unix::process::ExitStatusExt,
        process::{Command, Stdio},
    };
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_path_buf();
    let inspector_root = root.clone();
    let inspector = std::thread::spawn(move || {
        assert!(eventually(|| inspector_root.join("main").exists()));
        let main: i32 = std::fs::read_to_string(inspector_root.join("main"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut helper = Command::new("/bin/sh")
            .args([
                "-c",
                "sleep 10 & echo $! > \"$ORPHAN.tmp\"; mv \"$ORPHAN.tmp\" \"$ORPHAN\"; exit 23",
            ])
            .env("ORPHAN", inspector_root.join("orphan"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        assert!(eventually(|| inspector_root.join("orphan").exists()));
        let orphan: i32 = std::fs::read_to_string(inspector_root.join("orphan"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let adopted = eventually(|| {
            std::fs::read_to_string(format!("/proc/{orphan}/stat"))
                .ok()
                .and_then(|stat| {
                    stat.rsplit_once(") ")
                        .and_then(|(_, fields)| fields.split_whitespace().nth(1))
                        .map(str::to_owned)
                })
                .is_some_and(|parent| parent == std::process::id().to_string())
        });
        assert_eq!(unsafe { libc::kill(orphan, libc::SIGKILL) }, 0);
        let reaped = eventually(|| !std::path::Path::new(&format!("/proc/{orphan}")).exists());
        let helper_gone =
            eventually(|| !std::path::Path::new(&format!("/proc/{}", helper.id())).exists());
        let helper_reaped = helper_gone
            && helper
                .try_wait()
                .is_err_and(|error| error.raw_os_error() == Some(libc::ECHILD));
        let unrelated = Command::new("/bin/sleep")
            .arg("2")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        if signaled {
            assert_eq!(unsafe { libc::kill(main, libc::SIGTERM) }, 0);
        } else {
            std::fs::write(inspector_root.join("release"), "").unwrap();
        }
        (adopted, reaped, helper_reaped, orphan, helper, unrelated)
    });
    // Inherited SIG_IGN would otherwise make children unwaitable.
    assert_ne!(
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) },
        libc::SIG_ERR
    );
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "echo $$ > \"$ROOT/main.tmp\"; mv \"$ROOT/main.tmp\" \"$ROOT/main\"; i=0; while [ ! -f \"$ROOT/release\" ] && [ $i -lt 500 ]; do sleep .01; i=$((i+1)); done; exit 37"])
        .env("ROOT", &root).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let status = if std::process::id() == 1 {
        super::workload_wait::wait(&mut command)
    } else {
        super::workload_wait::wait_as_init(&mut command)
    }
    .unwrap();
    let (adopted, reaped, helper_reaped, orphan, mut helper, mut unrelated) =
        inspector.join().unwrap();
    let unrelated_running = unrelated.try_wait().unwrap().is_none();
    unrelated.kill().unwrap();
    unrelated.wait().unwrap();
    let _ = helper.wait();
    // Clean any orphan retained by a failing reaper before reporting the failure.
    unsafe {
        libc::waitpid(orphan, std::ptr::null_mut(), libc::WNOHANG);
    }
    assert!(
        adopted && reaped && helper_reaped,
        "adopted={adopted}, orphan reaped={reaped}, helper reaped={helper_reaped}"
    );
    assert!(unrelated_running, "init waited for an unrelated live child");
    if signaled {
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    } else {
        assert_eq!(status.code(), Some(37));
    }
}

struct UnreadBatch;
impl firemage_mount_sync::BatchInput for UnreadBatch {
    fn with_reader(
        &mut self,
        _: usize,
        _: &mut dyn FnMut(&mut dyn std::io::Read) -> std::io::Result<firemage_mount_types::Entry>,
    ) -> std::io::Result<firemage_mount_types::Entry> {
        panic!("revoked binding consumed batch input")
    }
}
