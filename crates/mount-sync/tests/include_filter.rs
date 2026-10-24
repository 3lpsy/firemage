mod support;
use firemage_mount_sync::{Coordinator, Endpoint, FilteredEndpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Limits, MountFilter};
use support::{Memory, directory_entry, file_entry, path};

fn filters(include: &[&str], ignore: &[&str]) -> MountFilter {
    MountFilter {
        include: include.iter().map(|value| (*value).into()).collect(),
        ignore: ignore.iter().map(|value| (*value).into()).collect(),
    }
}

fn wrap(memory: Memory, filter: &MountFilter) -> FilteredEndpoint<Memory> {
    FilteredEndpoint::with_filters(memory, &filter.include, &filter.ignore).unwrap()
}

#[test]
fn selected_descendants_keep_parents_without_exposing_siblings_or_excluded_subtrees() {
    let filter = filters(&["src/**/*.rs", "src/*.rs"], &["src/generated"]);
    let mut endpoint = wrap(
        Memory::default()
            .directory("src")
            .directory("src/nested")
            .directory("src/generated")
            .file("src/main.rs", b"main")
            .file("src/nested/lib.rs", b"lib")
            .file("src/private.txt", b"private")
            .file("src/generated/code.rs", b"generated"),
        &filter,
    );
    let manifest = endpoint.scan().unwrap();
    assert_eq!(
        manifest
            .keys()
            .map(|key| key.as_bytes())
            .collect::<Vec<_>>(),
        [
            b"src".as_slice(),
            b"src/main.rs",
            b"src/nested",
            b"src/nested/lib.rs"
        ]
    );
    assert!(endpoint.retained_directories().contains(&path("src")));
    let hidden = file_entry(b"private");
    assert!(
        endpoint
            .read(&path("src/private.txt"), &hidden, &mut Vec::new())
            .is_err()
    );
    assert!(endpoint.remove(&path("src/private.txt"), &hidden).is_err());
    assert!(
        endpoint
            .apply(
                &path("src/other.txt"),
                None,
                &hidden,
                &mut b"private".as_slice()
            )
            .is_err()
    );
    assert!(
        endpoint
            .apply(
                &path("src/generated"),
                None,
                &directory_entry(),
                &mut std::io::empty()
            )
            .is_err()
    );
    assert_eq!(
        endpoint.inner_mut().content("src/private.txt"),
        Some(b"private".as_slice())
    );
}

#[test]
fn empty_include_selects_nothing_and_rejects_direct_access() {
    let mut endpoint = wrap(Memory::default().file("file", b"one"), &filters(&[], &[]));
    assert!(endpoint.scan().unwrap().is_empty());
    let entry = file_entry(b"one");
    assert!(
        endpoint
            .read(&path("file"), &entry, &mut Vec::new())
            .is_err()
    );
    assert!(
        endpoint
            .apply(&path("new"), None, &entry, &mut b"one".as_slice())
            .is_err()
    );
    assert!(endpoint.remove(&path("file"), &entry).is_err());
    assert!(
        endpoint
            .apply(
                &path("parent"),
                None,
                &directory_entry(),
                &mut std::io::empty()
            )
            .is_err()
    );
    assert_eq!(
        endpoint.inner_mut().content("file"),
        Some(b"one".as_slice())
    );
}

#[test]
fn changing_include_preserves_unrelated_deletions_and_forgets_hidden_comparisons() {
    let state = tempfile::tempdir().unwrap();
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let all = filters(&["**"], &[]);
    let narrow = filters(&["src/*.rs"], &[]);
    coordinator.update_filters(&all).unwrap();
    let mut source = wrap(
        Memory::default()
            .directory("src")
            .file("src/kept.rs", b"k")
            .file("src/hidden.txt", b"h"),
        &all,
    );
    let mut guest = wrap(Memory::with_identity("guest"), &all);
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    coordinator.update_filters(&narrow).unwrap();
    drop(coordinator);
    let mut coordinator =
        Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let source_inner = std::mem::take(source.inner_mut());
    let guest_inner = std::mem::take(guest.inner_mut());
    source = wrap(source_inner, &narrow);
    guest = wrap(guest_inner, &narrow);
    for name in ["src/kept.rs", "src/hidden.txt"] {
        guest.inner_mut().manifest.remove(&path(name));
        guest.inner_mut().contents.remove(&path(name));
    }
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(!source.inner_mut().has("src/kept.rs"));
    assert!(source.inner_mut().has("src/hidden.txt"));
    coordinator.update_filters(&all).unwrap();
    source = wrap(std::mem::take(source.inner_mut()), &all);
    guest = wrap(std::mem::take(guest.inner_mut()), &all);
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        guest.inner_mut().content("src/hidden.txt"),
        Some(b"h".as_slice())
    );
    assert!(!guest.inner_mut().has("src/kept.rs"));
}

#[test]
fn include_globstar_directory_can_match_zero_directories_without_changing_excludes() {
    use firemage_mount_sync::FilterRules;
    let selected = FilterRules::new(&["**/*.rs".into()], &["blocked".into()]).unwrap();
    for name in ["main.rs", "src/main.rs", "src/nested/lib.rs"] {
        assert!(selected.is_selected(&path(name)), "{name}");
    }
    for name in ["main.txt", "blocked/main.rs", "src/private.txt"] {
        assert!(!selected.is_selected(&path(name)), "{name}");
    }
    let anchored = FilterRules::new(&["src/**/main.rs".into()], &[]).unwrap();
    assert!(anchored.is_selected(&path("src/main.rs")));
    assert!(anchored.is_selected(&path("src/nested/main.rs")));
    assert!(!anchored.is_selected(&path("other/main.rs")));
    let exact_name = FilterRules::new(&["**/main.rs".into()], &[]).unwrap();
    assert!(exact_name.is_selected(&path("main.rs")));
    assert!(exact_name.is_selected(&path("nested/main.rs")));
    assert!(!exact_name.is_selected(&path("domain.rs")));
    assert!(!exact_name.is_selected(&path("nested/domain.rs")));
    let repeated = FilterRules::new(&["**/src/**/main.rs".into()], &[]).unwrap();
    for name in ["src/main.rs", "project/src/nested/main.rs"] {
        assert!(repeated.is_selected(&path(name)), "{name}");
    }
    for name in ["prefixsrc/main.rs", "project/src/domain.rs"] {
        assert!(!repeated.is_selected(&path(name)), "{name}");
    }
    let embedded = FilterRules::new(&["prefix**/main.rs".into()], &[]).unwrap();
    assert!(embedded.is_selected(&path("prefix/main.rs")));
    assert!(embedded.is_selected(&path("prefix-other/main.rs")));
    assert!(!embedded.is_selected(&path("prefixmain.rs")));
    let legacy_excludes = FilterRules::new(&["**".into()], &["**/*.rs".into()]).unwrap();
    assert!(legacy_excludes.is_selected(&path("main.rs")));
    assert!(!legacy_excludes.is_selected(&path("src/main.rs")));
}
