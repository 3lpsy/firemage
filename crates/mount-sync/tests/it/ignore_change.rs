use crate::common;
use crate::common::Memory;
use firemage_mount_sync::{Coordinator, FilteredEndpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Limits};

fn coordinator(root: &tempfile::TempDir, limits: Limits) -> Coordinator {
    Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap()
}

/// Rewraps an endpoint with new ignore patterns, as a worker restarted on a new definition does.
fn rewrap(endpoint: &mut FilteredEndpoint<Memory>, patterns: &[&str]) {
    let patterns: Vec<String> = patterns.iter().map(|p| p.to_string()).collect();
    let inner = std::mem::take(endpoint.inner_mut());
    *endpoint = FilteredEndpoint::new(inner, &patterns).unwrap();
}

fn filtered(memory: Memory) -> FilteredEndpoint<Memory> {
    FilteredEndpoint::new(memory, &[]).unwrap()
}

#[test]
fn a_newly_ignored_path_stays_on_both_sides_and_stops_synchronizing() {
    let state = tempfile::tempdir().unwrap();
    let mut c = coordinator(&state, Limits::default());
    let mut source = filtered(Memory::default().directory("tmp").file("tmp/x", b"one"));
    let mut guest = filtered(Memory::with_identity("g"));
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(guest.inner_mut().content("tmp/x"), Some(&b"one"[..]));
    drop(c);
    let mut c = coordinator(&state, Limits::default());
    rewrap(&mut source, &["tmp"]);
    rewrap(&mut guest, &["tmp"]);
    source.inner_mut().write("tmp/x", b"two");
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(source.inner_mut().content("tmp/x"), Some(&b"two"[..]));
    assert_eq!(guest.inner_mut().content("tmp/x"), Some(&b"one"[..]));
}

#[test]
fn a_path_that_becomes_visible_reconciles_like_a_first_attachment() {
    let state = tempfile::tempdir().unwrap();
    let mut c = coordinator(&state, Limits::default());
    let mut source = filtered(
        Memory::default()
            .file("kept", b"k")
            .directory("tmp")
            .file("tmp/host", b"h")
            .file("tmp/shared", b"host"),
    );
    let mut guest = filtered(
        Memory::with_identity("g")
            .directory("tmp")
            .file("tmp/guest", b"g")
            .file("tmp/shared", b"guest"),
    );
    rewrap(&mut source, &["tmp"]);
    rewrap(&mut guest, &["tmp"]);
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(!guest.inner_mut().has("tmp/host"));
    drop(c);
    let mut c = coordinator(&state, Limits::default());
    rewrap(&mut source, &[]);
    rewrap(&mut guest, &[]);
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    for side in [source.inner_mut(), guest.inner_mut()] {
        assert_eq!(side.content("kept"), Some(&b"k"[..]));
        assert_eq!(side.content("tmp/host"), Some(&b"h"[..]));
        assert_eq!(side.content("tmp/guest"), Some(&b"g"[..]));
        assert_eq!(side.content("tmp/shared"), Some(&b"host"[..]));
    }
}

#[test]
fn limits_lowered_below_stored_state_refuse_to_open_it() {
    let state = tempfile::tempdir().unwrap();
    let mut c = coordinator(&state, Limits::default());
    let mut source = Memory::default().file("a", b"a").file("b", b"b");
    let mut guest = Memory::with_identity("g");
    c.synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    drop(c);
    let lowered = Limits {
        max_entries: 1,
        ..Limits::default()
    };
    assert!(Coordinator::open(state.path(), lowered, ConflictPolicy::HostWins).is_err());
}

#[test]
fn ignore_updates_preserve_other_deletions_and_reinclude_files_without_stale_deletions() {
    let state = tempfile::tempdir().unwrap();
    let mut c = coordinator(&state, Limits::default());
    c.update_ignores(&[]).unwrap();
    let mut source = filtered(Memory::default().file("kept", b"k").file("skip", b"old"));
    let mut a = filtered(Memory::with_identity("a"));
    let mut b = filtered(Memory::with_identity("b"));
    for (id, guest) in [("a", &mut a), ("b", &mut b)] {
        c.synchronize(id, &mut source, guest, Direction::Bidirectional)
            .unwrap();
    }
    // One peer deletes a tracked path; excluding another path must preserve this deletion evidence.
    a.inner_mut().manifest.remove(&common::path("kept"));
    a.inner_mut().contents.remove(&common::path("kept"));
    c.update_ignores(&["skip".into()]).unwrap();
    drop(c);
    let mut c = coordinator(&state, Limits::default());
    c.update_ignores(&["skip".into()]).unwrap();
    for endpoint in [&mut source, &mut a, &mut b] {
        rewrap(endpoint, &["skip"]);
    }
    source.inner_mut().manifest.remove(&common::path("skip"));
    source.inner_mut().contents.remove(&common::path("skip"));
    c.synchronize("a", &mut source, &mut a, Direction::Bidirectional)
        .unwrap();
    c.synchronize("b", &mut source, &mut b, Direction::Bidirectional)
        .unwrap();
    assert!(!source.inner_mut().has("kept"));
    assert!(!b.inner_mut().has("kept"));
    assert!(a.inner_mut().has("skip"));
    assert!(b.inner_mut().has("skip"));
    // A remove/add edit without an intervening sync also forgets the old excluded comparison.
    c.update_ignores(&[]).unwrap();
    drop(c);
    let mut c = coordinator(&state, Limits::default());
    c.update_ignores(&[]).unwrap();
    for endpoint in [&mut source, &mut a, &mut b] {
        rewrap(endpoint, &[]);
    }
    c.synchronize("a", &mut source, &mut a, Direction::Bidirectional)
        .unwrap();
    assert_eq!(source.inner_mut().content("skip"), Some(&b"old"[..]));
    assert_eq!(a.inner_mut().content("skip"), Some(&b"old"[..]));
}
