use super::*;
use crate::{Direction, Permissions};

fn attachment(id: &str, path: &str) -> AttachmentDefinition {
    AttachmentDefinition {
        mount_id: id.into(),
        guest_path: path.into(),
        direction: Direction::Bidirectional,
        read_only: false,
        startup: Default::default(),
        permissions: Permissions::default(),
    }
}

#[test]
fn rejects_reserved_and_overlapping_destinations_by_component() {
    for path in ["/run", "/run/private", "/firemage/input", "/proc", "/"] {
        assert!(ensure_guest_destinations(&[attachment("one", path)]).is_err());
    }
    for path in ["/work", "/work/child"] {
        assert!(
            ensure_guest_destinations(&[attachment("one", "/work"), attachment("two", path)])
                .is_err()
        );
    }
    assert!(
        ensure_guest_destinations(&[
            attachment("one", "/work"),
            attachment("two", "/workspace"),
            attachment("three", "/runtime")
        ])
        .is_ok()
    );
}

#[test]
fn explicit_owner_sentinels_are_rejected_but_unspecified_owners_are_valid() {
    let mut permissions = Permissions::default();
    assert!(permissions.ensure_valid().is_ok());
    permissions.uid = Some(u32::MAX);
    assert!(permissions.ensure_valid().is_err());
    permissions.uid = None;
    permissions.gid = Some(u32::MAX);
    assert!(permissions.ensure_valid().is_err());
}

#[test]
fn read_only_requires_one_way_and_changes_binding_identity() {
    let original = attachment("one", "/input");
    let mut candidate = original.clone();
    candidate.read_only = true;
    assert!(candidate.ensure_valid().is_err());
    for direction in [Direction::HostToVm, Direction::VmToHost] {
        candidate.direction = direction;
        assert!(candidate.ensure_valid().is_ok());
        let mut writable = candidate.clone();
        writable.read_only = false;
        assert!(!candidate.is_data_binding_equal(&writable));
        assert_eq!(
            candidate.is_guest_read_only(),
            direction == Direction::HostToVm
        );
    }
}
