mod support;
use firemage_mount_sync::{Coordinator, OperationContext};
use firemage_mount_types::{ConflictPolicy, Direction, Limits};
use support::Memory;

#[test]
fn fresh_objects_share_a_publication_barrier_and_are_not_reread_for_verification() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let context = OperationContext::new(&limits, None).unwrap();
    let mut coordinator = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
    coordinator.set_operation_context(Some(context.clone()));
    let mut source = Memory::default()
        .file("one", b"one")
        .file("two", b"two")
        .file("same", b"one");
    let mut guest = Memory::default();
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    let activity = context.activity().unwrap();
    assert_eq!(activity.metrics.object_directory_flushes, 1);
    assert_eq!(activity.metrics.recovery_bytes_verified, 0);
    assert_eq!(activity.metrics.staging_bytes_ready, 6);
    assert_eq!(activity.metrics.staging_bytes_total, 6);
    assert_eq!(activity.bytes_staged, 6);
    assert_eq!(guest.content("one"), Some(b"one".as_slice()));
    assert_eq!(guest.content("two"), Some(b"two".as_slice()));
    assert_eq!(guest.content("same"), Some(b"one".as_slice()));
    drop(coordinator);
    let mut reopened =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    reopened
        .synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(guest.content("same"), Some(b"one".as_slice()));
}

#[test]
fn transport_accounting_charges_only_remote_legs_in_either_direction() {
    for direction in [Direction::HostToVm, Direction::VmToHost] {
        for source_local in [false, true] {
            for guest_local in [false, true] {
                let root = tempfile::tempdir().unwrap();
                let limits = Limits::default();
                let context = OperationContext::new(&limits, None).unwrap();
                let mut coordinator =
                    Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
                coordinator.set_operation_context(Some(context.clone()));
                let mut source = Memory {
                    local: source_local,
                    ..Default::default()
                };
                let mut guest = Memory {
                    local: guest_local,
                    ..Default::default()
                };
                if direction == Direction::HostToVm {
                    source.write("payload", b"payload");
                } else {
                    guest.write("payload", b"payload");
                }
                coordinator
                    .synchronize("vm", &mut source, &mut guest, direction)
                    .unwrap();
                let activity = context.activity().unwrap();
                assert_eq!(
                    activity.metrics.transport_bytes,
                    7 * (u64::from(!source_local) + u64::from(!guest_local))
                );
                assert_eq!(activity.bytes_staged, 7);
                assert_eq!(activity.bytes_transferred, 7);
                assert_eq!(source.content("payload"), Some(b"payload".as_slice()));
                assert_eq!(guest.content("payload"), Some(b"payload".as_slice()));
            }
        }
    }
}
