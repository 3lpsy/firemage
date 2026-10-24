use super::*;
use firemage_mount_types::{ConflictPolicy, Entry, EntryKind, Limits};

fn path(bytes: impl AsRef<[u8]>) -> RelativePath {
    RelativePath::new(bytes.as_ref()).unwrap()
}

fn entry(byte: u8) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: 1,
            digest: [byte; 32],
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    }
}

#[test]
fn indexed_coverage_matches_inclusive_root_search_for_raw_paths() {
    let mut roots = BTreeSet::from([
        path(b"a"),
        path(b"a/nested"),
        path(b"ab/root"),
        path(b"\xff\x01"),
    ]);
    let mut queries = [
        b"a".as_slice(),
        b"a/file",
        b"a/nested",
        b"a/nested/file",
        b"a-/file",
        b"a./file",
        b"ab/file",
        b"ab/root",
        b"ab/rooted/file",
        b"\xff\x01",
        b"\xff\x01/file",
        b"\xff\x01x/file",
    ]
    .into_iter()
    .map(path)
    .collect::<Vec<_>>();
    let deep = vec![b"d".as_slice(); 127].join(&b'/');
    roots.insert(path(&deep));
    queries.push(path(&deep));
    queries.push(path([deep, b"/file".to_vec()].concat()));
    for index in 0..128 {
        let root = format!("root-{index:03}");
        roots.insert(path(&root));
        for suffix in ["", "/file", "x/file"] {
            queries.push(path(format!("{root}{suffix}")));
        }
    }
    for roots in [BTreeSet::new(), roots] {
        for query in &queries {
            let expected = roots
                .iter()
                .any(|root| query == root || query.is_descendant_of(root));
            assert_eq!(is_covered(&roots, query), expected, "{query}");
        }
    }
}

#[test]
fn only_other_attachment_conflict_roots_override_decisions() {
    let root = tempfile::tempdir().unwrap();
    let mut coordinator =
        Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    coordinator.journal.origins = [
        (path("a/nested/file"), "other".into()),
        (path("own/file"), "current".into()),
        (path("plain/seed"), "other".into()),
    ]
    .into();
    let rows = [
        ("a/child", false),
        ("a", true),
        ("a/nested", true),
        ("a/nested/missing", false),
        ("ab", true),
        ("a-", true),
        ("own", true),
        ("plain", false),
        ("plain/child", true),
    ];
    let mut decisions: Vec<_> = rows
        .iter()
        .map(|(name, conflict)| Decision {
            path: path(name),
            winner: Side::Source,
            entry: Some(entry(1)),
            conflict: *conflict,
        })
        .collect();
    let guest: Manifest = rows
        .iter()
        .filter(|(name, _)| *name != "a/nested/missing")
        .map(|(name, _)| {
            let mut value = entry(2);
            if matches!(*name, "a" | "a/nested" | "own" | "plain") {
                value.kind = EntryKind::Directory;
                value.mode = 0o755;
            }
            (path(name), value)
        })
        .collect();

    coordinator
        .prefer_other_vm_changes("current", &guest, &mut decisions)
        .unwrap();
    for (index, (decision, (name, conflict))) in decisions.iter().zip(rows).enumerate() {
        assert_eq!(decision.path, path(name));
        assert_eq!(decision.conflict, conflict);
        if index < 4 {
            assert_eq!(decision.winner, Side::Guest);
            assert_eq!(decision.entry, guest.get(&decision.path).cloned());
        } else {
            assert_eq!(decision.winner, Side::Source);
            assert_eq!(decision.entry, Some(entry(1)));
        }
    }
}
