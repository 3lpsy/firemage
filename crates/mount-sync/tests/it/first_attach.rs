use crate::common;
use crate::common::Memory;
use firemage_mount_sync::Coordinator;
use firemage_mount_types::{ConflictPolicy, Direction, Limits};

fn coordinator(root: &tempfile::TempDir) -> Coordinator {
    Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap()
}

#[test]
fn vm_to_host_first_sync_keeps_host_only_files() {
    let state = tempfile::tempdir().unwrap();
    let mut c = coordinator(&state);
    let mut source = Memory::default()
        .directory("src")
        .file("src/main.rs", b"fn main() {}")
        .file("README", b"host");
    let mut guest = Memory::with_identity("g").file("out", b"built");
    c.synchronize("vm", &mut source, &mut guest, Direction::VmToHost)
        .unwrap();
    assert_eq!(source.content("src/main.rs"), Some(&b"fn main() {}"[..]));
    assert_eq!(source.content("README"), Some(&b"host"[..]));
    assert_eq!(source.content("out"), Some(&b"built"[..]));
    // Host-only files never flow into a vm-to-host guest.
    assert!(!guest.has("README"));
    guest.write("out", b"rebuilt");
    c.synchronize("vm", &mut source, &mut guest, Direction::VmToHost)
        .unwrap();
    assert_eq!(source.content("out"), Some(&b"rebuilt"[..]));
    assert_eq!(source.content("README"), Some(&b"host"[..]));
    assert!(source.has("src/main.rs"));
}

#[test]
fn vm_to_host_keeps_authority_after_baseline_expiry_and_host_edits() {
    let state = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_baseline_revisions: 1,
        ..Limits::default()
    };
    let mut c = Coordinator::open(state.path(), limits, ConflictPolicy::HostWins).unwrap();
    let mut source = Memory::default().file("file", b"host");
    let mut guest = Memory::with_identity("vm").file("file", b"guest");
    c.synchronize("vm", &mut source, &mut guest, Direction::VmToHost)
        .unwrap();
    let mut peer = Memory::with_identity("peer");
    for version in [b"peer1", b"peer2", b"peer3"] {
        peer.write("file", version);
        c.synchronize("peer", &mut source, &mut peer, Direction::VmToHost)
            .unwrap();
    }
    c.synchronize("vm", &mut source, &mut guest, Direction::VmToHost)
        .unwrap();
    assert_eq!(guest.content("file"), Some(&b"guest"[..]));
    assert_eq!(source.content("file"), Some(&b"guest"[..]));
    source.write("file", b"host edit");
    c.synchronize("vm", &mut source, &mut guest, Direction::VmToHost)
        .unwrap();
    assert_eq!(source.content("file"), Some(&b"guest"[..]));
    guest.manifest.remove(&common::path("file"));
    guest.contents.remove(&common::path("file"));
    c.synchronize("vm", &mut source, &mut guest, Direction::VmToHost)
        .unwrap();
    assert!(!source.has("file"));
}

#[test]
fn host_to_vm_first_sync_keeps_guest_only_files() {
    let state = tempfile::tempdir().unwrap();
    let mut c = coordinator(&state);
    let mut source = Memory::default().file("config", b"host");
    let mut guest = Memory::with_identity("g")
        .directory("cache")
        .file("cache/data", b"image")
        .file("config", b"image default");
    c.synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(guest.content("config"), Some(&b"host"[..]));
    assert_eq!(guest.content("cache/data"), Some(&b"image"[..]));
    assert!(!source.has("cache"));
    source.write("config", b"host v2");
    c.synchronize("vm", &mut source, &mut guest, Direction::HostToVm)
        .unwrap();
    assert_eq!(guest.content("config"), Some(&b"host v2"[..]));
    assert_eq!(guest.content("cache/data"), Some(&b"image"[..]));
}

#[test]
fn bidirectional_first_sync_copies_both_ways() {
    let state = tempfile::tempdir().unwrap();
    let mut c = coordinator(&state);
    let mut source = Memory::default().file("host", b"h");
    let mut guest = Memory::with_identity("g").file("guest", b"g");
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    for side in [&source, &guest] {
        assert_eq!(side.content("host"), Some(&b"h"[..]));
        assert_eq!(side.content("guest"), Some(&b"g"[..]));
    }
}
