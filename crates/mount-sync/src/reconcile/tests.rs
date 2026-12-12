use super::*;

fn path(bytes: impl AsRef<[u8]>) -> RelativePath {
    RelativePath::new(bytes.as_ref()).unwrap()
}

fn file(byte: u8) -> Entry {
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
fn indexed_ancestor_matches_reverse_insertion_search_for_raw_paths() {
    let mut roots = BTreeMap::from([
        (path(b"a"), Side::Source),
        (path(b"a/nested"), Side::Guest),
        (path(b"ab/root"), Side::Source),
        (path(b"\xff\x01"), Side::Guest),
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
    roots.insert(path(&deep), Side::Source);
    queries.push(path(&deep));
    queries.push(path([deep, b"/file".to_vec()].concat()));
    for index in 0..128 {
        let root = format!("root-{index:03}");
        let winner = if index % 2 == 0 {
            Side::Source
        } else {
            Side::Guest
        };
        roots.insert(path(&root), winner);
        for suffix in ["", "/file", "x/file"] {
            queries.push(path(format!("{root}{suffix}")));
        }
    }
    for roots in [BTreeMap::new(), roots] {
        // Production inserts roots while traversing the same sorted path order.
        let inserted: Vec<_> = roots.iter().collect();
        for query in &queries {
            let expected = inserted
                .iter()
                .rev()
                .find(|(root, _)| query.is_descendant_of(root))
                .map(|(_, side)| **side);
            assert_eq!(ancestor_winner(&roots, query), expected, "{query}");
        }
    }
}

#[test]
fn nested_directory_conflicts_inherit_the_winner_across_intervening_siblings() {
    let directory = Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        ..file(0)
    };
    let prior = Manifest::from([
        (path("a"), directory.clone()),
        (path("a-"), file(0)),
        (path("a/child"), file(0)),
        (path("a/nested"), directory),
        (path("a/nested/child"), file(0)),
        (path("ab"), file(0)),
    ]);
    let baseline = Baseline {
        source: prior.clone(),
        guest: prior.clone(),
        ..Baseline::default()
    };
    let mut source = prior;
    source.insert(path("a/nested/child"), file(1));
    let guest = Manifest::from([(path("a-"), file(2)), (path("ab"), file(3))]);
    for policy in [ConflictPolicy::HostWins, ConflictPolicy::VmWins] {
        for direction in [
            Direction::Bidirectional,
            Direction::HostToVm,
            Direction::VmToHost,
        ] {
            let decisions = reconcile(&source, &guest, Some(&baseline), policy, direction);
            let names: Vec<_> = decisions
                .iter()
                .map(|decision| decision.path.clone())
                .collect();
            assert_eq!(
                names,
                ["a", "a-", "a/child", "a/nested", "a/nested/child", "ab"].map(path)
            );
            let tree_winner = match (direction, policy) {
                (Direction::HostToVm, _) | (Direction::Bidirectional, ConflictPolicy::HostWins) => {
                    Side::Source
                }
                _ => Side::Guest,
            };
            for decision in decisions {
                let tree = decision.path == path("a") || decision.path.is_descendant_of(&path("a"));
                let winner = if tree {
                    tree_winner
                } else if direction == Direction::HostToVm {
                    Side::Source
                } else {
                    Side::Guest
                };
                assert_eq!(decision.winner, winner);
                assert_eq!(decision.conflict, tree);
                let manifest = if winner == Side::Source {
                    &source
                } else {
                    &guest
                };
                assert_eq!(decision.entry, manifest.get(&decision.path).cloned());
            }
        }
    }
}
