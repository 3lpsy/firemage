use super::{cli::Options, deadline::Socket, socket, view::ProgressView, wait::Selection, wire};
use firemage_mount_types::*;
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::{fs::symlink, net::UnixStream},
    time::{Duration, Instant},
};

#[test]
fn empty_status_always_reports_availability_and_run_phase() {
    for (status, expected) in [
        (
            VmMountStatus::default(),
            "Mount status: Unavailable; run: Unavailable.\n",
        ),
        (
            VmMountStatus {
                availability: MountStatusAvailability::Current,
                phase: MountRunPhase::Preparing,
                run_token: Some(RUN.into()),
                mounts: vec![],
            },
            "Mount status: Current; run: Preparing.\n",
        ),
    ] {
        let mut output = vec![];
        super::cli::print(&status, false, &mut output).unwrap();
        assert_eq!(String::from_utf8(output).unwrap(), expected);
    }
}

const RUN: &str = "12345678-1234-1234-1234-123456789abc";

fn status() -> VmMountStatus {
    VmMountStatus {
        availability: MountStatusAvailability::Current,
        phase: MountRunPhase::Active,
        run_token: Some(RUN.into()),
        mounts: vec![MountAttachmentStatus {
            mount_id: "source".into(),
            guest_path: "/workspace".into(),
            startup: MountStartup::Background,
            boot_startup: Some(MountStartup::Background),
            run_token: Some(RUN.into()),
            binding_generation: Some(1),
            initial: MountInitialState::Complete,
            health: MountHealth::Healthy,
            completed_revision: Some(9),
            completed_at_ms: Some(1),
            error: None,
        }],
    }
}

#[test]
fn wait_rejects_replaced_suspended_and_unusable_bindings_before_historical_completion() {
    let original = status();
    let selected = Selection::new(&original, Some("/workspace")).unwrap();
    let mut changed = original.clone();
    changed.mounts[0].health = MountHealth::Disconnected;
    assert!(selected.is_complete(&changed).unwrap());
    changed.mounts[0].health = MountHealth::Retrying;
    changed.mounts[0].error = Some(MountProgressError::new(MountErrorCode::SourceUnavailable));
    assert!(selected.is_complete(&changed).unwrap());
    changed.phase = MountRunPhase::Suspended;
    assert_eq!(selected.is_complete(&changed).unwrap_err().0, 5);
    changed = original.clone();
    changed.mounts[0].binding_generation = Some(2);
    assert_eq!(selected.is_complete(&changed).unwrap_err().0, 3);
    changed = original.clone();
    changed.mounts.clear();
    assert_eq!(selected.is_complete(&changed).unwrap_err().0, 3);
    changed = original.clone();
    changed.mounts[0].health = MountHealth::Failed;
    assert_eq!(selected.is_complete(&changed).unwrap_err().0, 5);
    changed = original.clone();
    changed.mounts[0].error = Some(MountProgressError::new(MountErrorCode::BindingUnavailable));
    assert_eq!(selected.is_complete(&changed).unwrap_err().0, 5);
    changed = original.clone();
    changed.run_token = Some("12345678-1234-1234-1234-123456789abd".into());
    assert_eq!(selected.is_complete(&changed).unwrap_err().0, 5);
    changed = original;
    changed.availability = MountStatusAvailability::Stale;
    assert_eq!(selected.is_complete(&changed).unwrap_err().0, 5);
}

#[test]
fn wait_pins_the_selected_set_and_requires_every_original_binding() {
    let mut current = status();
    let mut other = current.mounts[0].clone();
    other.mount_id = "other".into();
    other.guest_path = "/other".into();
    other.initial = MountInitialState::Pending;
    other.health = MountHealth::Syncing;
    current.mounts.push(other);
    let all = Selection::new(&current, None).unwrap();
    assert!(!all.is_complete(&current).unwrap());
    let selected = Selection::new(&current, Some("/workspace")).unwrap();
    assert!(selected.is_complete(&current).unwrap());
    assert_eq!(
        Selection::new(&current, Some("/not-a-binding"))
            .unwrap_err()
            .0,
        3
    );
}

#[test]
fn wait_arguments_require_a_finite_explicit_timeout_and_known_shape() {
    let parse = |args: &[&str]| Options::parse(args.iter().map(|arg| (*arg).into()).collect());
    let options = parse(&["wait", "/workspace", "--timeout", "86400", "--json"]).unwrap();
    assert_eq!(options.timeout, Some(Duration::from_secs(86400)));
    assert!(options.json);
    for args in [
        vec!["wait"],
        vec!["wait", "--timeout", "0"],
        vec!["wait", "--timeout", "86401"],
        vec!["wait", "--timeout", "-1"],
        vec!["status", "--timeout", "10"],
        vec!["status", "/workspace/../private"],
        vec!["status", "--json", "--json"],
        vec!["wait", "--timeout", "5", "--timeout", "6"],
    ] {
        assert_eq!(parse(&args).err().unwrap().0, 2);
    }
}

#[test]
fn public_query_rejects_mutations_extra_fields_and_oversized_headers() {
    for query in [
        br#"{"version":1,"command":"ready"}"#.as_slice(),
        br#"{"version":1,"command":"status","token":"private"}"#,
    ] {
        let mut bytes = vec![];
        wire::write_bytes(&mut bytes, query).unwrap();
        assert!(wire::read_query(&mut bytes.as_slice()).is_err());
    }
    assert!(wire::read_query(&mut 129u32.to_be_bytes().as_slice()).is_err());
}

#[test]
fn a_partial_header_cannot_extend_the_absolute_public_deadline() {
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let mut reader = Socket::new(reader, Duration::from_millis(65)).unwrap();
    let thread = std::thread::spawn(move || {
        for byte in [0, 0, 0, 20] {
            std::thread::sleep(Duration::from_millis(25));
            let _ = writer.write_all(&[byte]);
        }
    });
    let start = Instant::now();
    let error = wire::read_query(&mut reader).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(start.elapsed() < Duration::from_millis(200));
    thread.join().unwrap();
}

#[test]
fn progress_publication_is_atomic_bounded_and_uses_safe_errors() {
    let view = ProgressView::new().unwrap();
    let current = status();
    view.publish(current.clone()).unwrap();
    let snapshot = view.snapshot().unwrap();
    let mut invalid = current.clone();
    invalid.mounts[0].error = Some(MountProgressError {
        code: MountErrorCode::SyncRetrying,
        message: "host path and credentials".into(),
    });
    assert!(view.publish(invalid).is_err());
    assert_eq!(view.status().unwrap(), current);
    let mut oversized = current;
    for i in 1..32 {
        let mut mount = oversized.mounts[0].clone();
        mount.mount_id = format!("mount{i}");
        mount.guest_path = format!("/{}{}", "a".repeat(4000), i);
        oversized.mounts.push(mount);
    }
    assert!(view.publish(oversized).is_err());
    assert_eq!(view.snapshot().unwrap().bytes, snapshot.bytes);
    assert!(
        !String::from_utf8(snapshot.bytes.clone())
            .unwrap()
            .contains("host path")
    );
}

#[test]
fn public_socket_never_retires_a_regular_file_or_symlink() {
    let root = tempfile::tempdir().unwrap();
    let directory = File::open(root.path()).unwrap();
    let path = root.path().join("status.sock");
    std::fs::write(&path, b"private").unwrap();
    assert!(socket::bind(&directory).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"private");
    std::fs::remove_file(&path).unwrap();
    symlink(root.path().join("missing"), &path).unwrap();
    assert!(socket::bind(&directory).is_err());
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn status_socket_binding_stays_with_its_directory_descriptor() {
    let root = tempfile::tempdir().unwrap();
    let original = root.path().join("original");
    let moved = root.path().join("moved");
    std::fs::create_dir(&original).unwrap();
    let directory = File::open(&original).unwrap();
    std::fs::rename(&original, &moved).unwrap();
    std::fs::create_dir(&original).unwrap();
    std::fs::write(original.join("status.sock"), b"keep").unwrap();
    let listener = socket::bind_for_test(&directory).unwrap();
    let mut client = UnixStream::connect(moved.join("status.sock")).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    client.write_all(b"x").unwrap();
    let mut byte = [0];
    server.read_exact(&mut byte).unwrap();
    assert_eq!(&byte, b"x");
    assert_eq!(
        std::fs::read(original.join("status.sock")).unwrap(),
        b"keep"
    );
}

#[test]
fn maximum_admitted_escaped_identities_publish_with_all_completion_fields() {
    let make = |size| {
        (0..MAX_MOUNT_STATUS_BINDINGS)
            .map(|index| AttachmentDefinition {
                mount_id: format!("mount-{index}"),
                guest_path: format!("/workspace/{index}/{}", "\"".repeat(size)),
                direction: Direction::Bidirectional,
                read_only: false,
                startup: MountStartup::Blocking,
                permissions: Default::default(),
            })
            .collect::<Vec<_>>()
    };
    let (mut lower, mut upper) = (1, 4000);
    while lower + 1 < upper {
        let middle = (lower + upper) / 2;
        if ensure_mount_progress_capacity(&make(middle)).is_ok() {
            lower = middle;
        } else {
            upper = middle;
        }
    }
    let attachments = make(lower);
    ensure_mount_progress_capacity(&attachments).unwrap();
    assert!(ensure_mount_progress_capacity(&make(upper)).is_err());
    let mut progress = status();
    progress.mounts = attachments
        .iter()
        .map(|attachment| MountAttachmentStatus {
            mount_id: attachment.mount_id.clone(),
            guest_path: attachment.guest_path.clone(),
            startup: attachment.startup,
            boot_startup: Some(MountStartup::Background),
            run_token: Some(RUN.into()),
            binding_generation: Some(u64::MAX),
            initial: MountInitialState::Complete,
            health: MountHealth::Disconnected,
            completed_revision: Some(u64::MAX),
            completed_at_ms: Some(u64::MAX),
            error: Some(MountProgressError::new(MountErrorCode::SourceUnavailable)),
        })
        .collect();
    let view = ProgressView::new().unwrap();
    view.publish(progress).unwrap();
    assert!(view.snapshot().unwrap().bytes.len() + 4 <= MAX_PUBLIC_MOUNT_STATUS_BYTES);
}
