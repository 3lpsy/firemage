use crate::common;
use crate::common::Memory;
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{ConflictPolicy, Direction, Limits};

fn project() -> Memory {
    Memory::default()
        .directory("src")
        .file("src/lib.rs", b"pub fn f() {}")
        .file("Cargo.toml", b"[package]")
}

#[test]
fn fresh_guest_disk_is_a_first_attach_not_a_deletion() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = project();
    let mut run_one = Memory::with_identity("run-one");
    c.synchronize("job", &mut source, &mut run_one, Direction::Bidirectional)
        .unwrap();
    assert!(run_one.has("src/lib.rs"));
    // The next Job run boots an empty clone of the base with a new guest identity.
    let mut run_two = Memory::with_identity("run-two");
    c.synchronize("job", &mut source, &mut run_two, Direction::Bidirectional)
        .unwrap();
    assert_eq!(source.content("src/lib.rs"), Some(&b"pub fn f() {}"[..]));
    assert_eq!(source.content("Cargo.toml"), Some(&b"[package]"[..]));
    assert!(run_two.has("src/lib.rs"));
}

#[test]
fn same_guest_identity_still_propagates_deletions() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = project();
    let mut guest = Memory::with_identity("disk");
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    guest.manifest.remove(&common::path("Cargo.toml"));
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(!source.has("Cargo.toml"));
}

#[test]
fn forgotten_attachment_restarts_as_first_attach() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = project();
    let mut guest = Memory::with_identity("disk");
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    c.forget("vm").unwrap();
    guest.manifest.clear();
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(source.has("src/lib.rs"));
}

#[test]
fn retain_drops_baselines_of_detached_vms() {
    let state = tempfile::tempdir().unwrap();
    let open = || Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins);
    let mut c = open().unwrap();
    let mut source = project();
    let (mut kept, mut removed) = (Memory::default(), Memory::default());
    c.synchronize("kept", &mut source, &mut kept, Direction::Bidirectional)
        .unwrap();
    c.synchronize(
        "removed",
        &mut source,
        &mut removed,
        Direction::Bidirectional,
    )
    .unwrap();
    c.retain(&["kept".to_string()].into()).unwrap();
    drop(c);
    let mut c = open().unwrap();
    // Without its baseline, the same empty guest is a first attachment again.
    removed.manifest.clear();
    c.synchronize(
        "removed",
        &mut source,
        &mut removed,
        Direction::Bidirectional,
    )
    .unwrap();
    assert!(source.has("Cargo.toml"));
    kept.manifest.remove(&common::path("Cargo.toml"));
    c.synchronize("kept", &mut source, &mut kept, Direction::Bidirectional)
        .unwrap();
    assert!(!source.has("Cargo.toml"));
}

#[test]
fn binding_generation_commits_with_baseline_and_preserves_other_attachments() {
    let state = tempfile::tempdir().unwrap();
    let open =
        || Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut c = open();
    let mut source = project();
    let (mut changed, mut unchanged) = (
        Memory::with_identity("same-disk"),
        Memory::with_identity("other-disk"),
    );
    c.set_binding_generation("changed", 1);
    c.set_binding_generation("unchanged", 9);
    c.synchronize(
        "changed",
        &mut source,
        &mut changed,
        Direction::Bidirectional,
    )
    .unwrap();
    c.synchronize(
        "unchanged",
        &mut source,
        &mut unchanged,
        Direction::Bidirectional,
    )
    .unwrap();
    changed.manifest.clear();
    c.set_binding_generation("changed", 2);
    c.synchronize(
        "changed",
        &mut source,
        &mut changed,
        Direction::Bidirectional,
    )
    .unwrap();
    assert!(source.has("Cargo.toml"));
    drop(c);
    // A retry after the baseline commit must retain its new generation and propagate real deletion.
    let mut c = open();
    c.set_binding_generation("changed", 2);
    c.set_binding_generation("unchanged", 9);
    changed.manifest.remove(&common::path("Cargo.toml"));
    c.synchronize(
        "changed",
        &mut source,
        &mut changed,
        Direction::Bidirectional,
    )
    .unwrap();
    assert!(!source.has("Cargo.toml"));
    unchanged.manifest.remove(&common::path("src/lib.rs"));
    c.synchronize(
        "unchanged",
        &mut source,
        &mut unchanged,
        Direction::Bidirectional,
    )
    .unwrap();
    assert!(!source.has("src/lib.rs"));
}

#[test]
fn unchanged_binding_renewal_keeps_pending_deletions_and_other_vms_baselines() {
    let state = tempfile::tempdir().unwrap();
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut source = project();
    let mut target = Memory::with_identity("target");
    let mut sibling = Memory::with_identity("sibling");
    c.set_binding_generation("target", 1);
    c.set_binding_generation("sibling", 9);
    c.synchronize("target", &mut source, &mut target, Direction::Bidirectional)
        .unwrap();
    c.synchronize(
        "sibling",
        &mut source,
        &mut sibling,
        Direction::Bidirectional,
    )
    .unwrap();
    source.manifest.remove(&common::path("Cargo.toml"));
    c.renew_binding_generation("target", 1, 2).unwrap();
    drop(c);
    let mut c =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    c.renew_binding_generation("target", 1, 2).unwrap();
    c.set_binding_generation("sibling", 9);
    c.synchronize("target", &mut source, &mut target, Direction::Bidirectional)
        .unwrap();
    assert!(!target.has("Cargo.toml"));
    assert!(!source.has("Cargo.toml"));
    sibling.manifest.remove(&common::path("src/lib.rs"));
    c.synchronize(
        "sibling",
        &mut source,
        &mut sibling,
        Direction::Bidirectional,
    )
    .unwrap();
    assert!(!source.has("src/lib.rs"));
    assert!(!sibling.has("Cargo.toml"));
}

#[test]
fn retry_after_an_unfinished_config_edit_uses_first_attachment_semantics() {
    let state = tempfile::tempdir().unwrap();
    let open =
        || Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut c = open();
    let mut source = project();
    let mut guest = Memory::with_identity("same-disk");
    c.set_binding_generation("target", 1);
    c.synchronize("target", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    // The edited generation never synchronized, so its Retry cannot reuse generation 1 facts.
    c.set_binding_generation("target", 2);
    guest.manifest.remove(&common::path("Cargo.toml"));
    c.renew_binding_generation("target", 2, 3).unwrap();
    drop(c);
    let mut c = open();
    c.renew_binding_generation("target", 2, 3).unwrap();
    c.synchronize("target", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(source.has("Cargo.toml"));
    assert!(guest.has("Cargo.toml"));
}
