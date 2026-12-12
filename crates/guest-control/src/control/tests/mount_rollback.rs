use super::*;
use crate::mounts::{RootMetadata, RootOperations, RootSystem};
use firemage_guest_control_protocol::Binding;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{AttachmentDefinition, Direction, GuestAttachmentConfig, Permissions};
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::{io, path::Path};

fn binding(root: &Path, id: &str, generation: u64, mode: u32) -> Binding {
    Binding {
        generation,
        config: GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: AttachmentDefinition {
                mount_id: id.into(),
                guest_path: root.join(id).to_str().unwrap().into(),
                direction: Direction::Bidirectional,
                read_only: false,
                startup: Default::default(),
                permissions: Permissions {
                    directory_mode: mode,
                    ..Default::default()
                },
            },
            limits: Default::default(),
            ignore: vec![],
        },
    }
}

struct Failures(usize);
impl RootOperations for Failures {
    fn apply(&mut self, directory: &File, permissions: &Permissions) -> io::Result<()> {
        self.0 += 1;
        RootSystem.apply(directory, permissions)?;
        if self.0 == 2 {
            Err(io::Error::other("injected metadata commit failure"))
        } else {
            Ok(())
        }
    }
    fn restore(&mut self, directory: &File, metadata: RootMetadata) -> io::Result<()> {
        if directory.metadata()?.mode() & 0o777 == 0o770 {
            Err(io::Error::other("injected rollback failure\n".repeat(100)))
        } else {
            RootSystem.restore(directory, metadata)
        }
    }
}

fn apply(
    state: &mut Control,
    request: &Request,
    operations: &mut impl RootOperations,
) -> firemage_guest_control_protocol::Response {
    state.apply_using(
        request.clone(),
        firemage_guest_control_protocol::encode(request).unwrap(),
        Some(true),
        operations,
    )
}

#[test]
fn failed_mount_replacement_reports_fencing_without_advancing_generation_or_cache() {
    let root = tempfile::tempdir().unwrap();
    let desired = vec![
        binding(root.path(), "healthy", 1, 0o752),
        binding(root.path(), "one", 1, 0o750),
        binding(root.path(), "two", 1, 0o751),
    ];
    let registry = crate::mounts::Registry::new().unwrap();
    registry.replace(desired.clone()).unwrap();
    let mut old_endpoint = registry.fenced_endpoint_for_test("one").unwrap();
    let healthy = registry.get("healthy").unwrap();
    let mut state = Control {
        generation: 0,
        completed: VecDeque::new(),
        mounts: registry.clone(),
        terminal: Terminal::unavailable(),
        freezer: true,
        mount_listener: true,
        missing: vec![],
        usb: crate::usb::Registry::unavailable(),
    };
    assert_eq!(
        serde_json::to_value(&desired).unwrap(),
        serde_json::to_value(&state.status().mounts).unwrap()
    );
    let successful = Request {
        version: VERSION,
        request_id: "cached".into(),
        expected_generation: 0,
        generation: 1,
        command: Command::Terminal { config: None },
    };
    assert!(
        apply(&mut state, &successful, &mut RootSystem)
            .error
            .is_none()
    );
    let cache = serde_json::to_vec(&state.completed).unwrap();
    let mut request = Request {
        version: VERSION,
        request_id: "replace".into(),
        expected_generation: 1,
        generation: 2,
        command: Command::ReplaceMounts {
            bindings: vec![
                binding(root.path(), "one", 2, 0o770),
                binding(root.path(), "two", 2, 0o771),
                desired[0].clone(),
            ],
        },
    };
    let failed = apply(&mut state, &request, &mut Failures(0));
    assert!(failed.error.as_ref().unwrap().contains("rollback failed"));
    assert!(failed.error.as_ref().unwrap().chars().count() <= 1024);
    assert_eq!(state.generation, 1);
    assert_eq!(failed.status.generation, 1);
    assert_eq!(serde_json::to_vec(&state.completed).unwrap(), cache);
    assert_eq!(failed.status.mounts.len(), 2);
    assert!(
        failed
            .status
            .mounts
            .iter()
            .all(|binding| binding.config.attachment.mount_id != "one")
    );
    assert_eq!(failed.status.missing.len(), 1);
    assert!(failed.status.missing[0].contains("one root permission rollback failed"));
    assert!(failed.status.missing[0].chars().count() <= 256);
    assert!(!failed.status.missing[0].chars().any(char::is_control));
    assert!(failed.status.freezer);
    assert!(old_endpoint.scan().is_err());
    assert!(std::sync::Arc::ptr_eq(
        &healthy,
        &registry.get("healthy").unwrap()
    ));
    assert_eq!(
        serde_json::to_value(&state.status().mounts).unwrap(),
        serde_json::to_value(&failed.status.mounts).unwrap()
    );
    assert!(
        state
            .status()
            .missing
            .iter()
            .any(|reason| reason == &failed.status.missing[0])
    );

    // Host reconciliation compares exact desired bindings with the usable status, including generations.
    assert_ne!(
        serde_json::to_value(&desired).unwrap(),
        serde_json::to_value(&failed.status.mounts).unwrap()
    );
    let replay = apply(&mut state, &successful, &mut RootSystem);
    assert!(replay.error.is_none());
    assert_eq!(replay.status.missing, failed.status.missing);
    assert_eq!(serde_json::to_vec(&state.completed).unwrap(), cache);

    request.command = Command::ReplaceMounts {
        bindings: desired.clone(),
    };
    let repaired = apply(&mut state, &request, &mut RootSystem);
    assert!(repaired.error.is_none());
    assert_eq!(repaired.status.generation, 2);
    assert!(repaired.status.missing.is_empty());
    assert_eq!(
        serde_json::to_value(&repaired.status.mounts).unwrap(),
        serde_json::to_value(&desired).unwrap()
    );
    assert!(old_endpoint.scan().is_err());
    assert!(
        registry
            .fenced_endpoint_for_test("one")
            .unwrap()
            .scan()
            .is_ok()
    );
    assert!(std::sync::Arc::ptr_eq(
        &healthy,
        &registry.get("healthy").unwrap()
    ));
    assert_eq!(state.completed.len(), 2);
    assert!(apply(&mut state, &request, &mut RootSystem).error.is_none());
    assert_eq!(state.completed.len(), 2);
}

#[test]
fn live_ignore_replacement_fences_old_endpoint_and_preserves_binding_generation() {
    let root = tempfile::tempdir().unwrap();
    let original = binding(root.path(), "project", 1, 0o750);
    let registry = crate::mounts::Registry::new().unwrap();
    registry.replace(vec![original.clone()]).unwrap();
    std::fs::write(root.path().join("project/hidden"), b"keep").unwrap();
    let mut old = registry.fenced_endpoint_for_test("project").unwrap();
    let mut changed = original.clone();
    changed.config.ignore.push("hidden".into());
    registry.replace(vec![changed]).unwrap();
    assert!(old.scan().is_err());
    let mut current = registry.fenced_endpoint_for_test("project").unwrap();
    assert!(current.scan().unwrap().is_empty());
    assert_eq!(
        std::fs::read(root.path().join("project/hidden")).unwrap(),
        b"keep"
    );
    registry.replace(vec![original]).unwrap();
    assert!(current.scan().is_err());
    assert_eq!(
        registry
            .fenced_endpoint_for_test("project")
            .unwrap()
            .scan()
            .unwrap()
            .len(),
        1
    );
}
