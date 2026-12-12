use super::*;

fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes()).unwrap()
}

fn entry(leader: Option<&str>) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: 0,
            digest: [0; 32],
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: leader.map(path),
        modified_ns: None,
    }
}

#[test]
fn ordinary_files_need_no_group_index_during_construction_or_replacement() {
    let manifest = (0..2048)
        .map(|index| (path(&format!("file-{index}")), entry(None)))
        .collect();
    let mut tree = MutationTree::new(manifest);
    assert!(tree.groups.is_empty());
    tree.apply(&path("file-0"), Some(entry(None))).unwrap();
    tree.apply(&path("file-1"), None).unwrap();
    tree.apply(&path("new"), Some(entry(None))).unwrap();
    assert_eq!(tree.manifest.len(), 2048);
    assert!(tree.groups.is_empty());
}

#[test]
fn first_follower_creates_a_group_and_removing_either_member_collapses_it() {
    for removed in ["a", "b"] {
        let mut tree = MutationTree::new(Manifest::from([(path("a"), entry(None))]));
        tree.apply(&path("b"), Some(entry(Some("a")))).unwrap();
        assert_eq!(
            tree.groups[&path("a")],
            BTreeSet::from([path("a"), path("b")])
        );
        tree.apply(&path(removed), None).unwrap();
        let survivor = if removed == "a" { "b" } else { "a" };
        assert_eq!(tree.manifest[&path(survivor)].hardlink, None);
        assert!(tree.groups.is_empty());
        tree.apply(&path("c"), Some(entry(Some(survivor)))).unwrap();
        assert_eq!(tree.groups[&path(survivor)].len(), 2);
    }
}

#[test]
fn replacing_a_leader_promotes_its_remaining_group_without_linking_the_replacement() {
    let mut tree = MutationTree::new(Manifest::from([
        (path("a"), entry(None)),
        (path("b"), entry(Some("a"))),
        (path("c"), entry(Some("a"))),
        (path("unrelated"), entry(None)),
    ]));
    assert_eq!(tree.groups.len(), 1);
    let mut replacement = entry(None);
    replacement.mode = 0o755;
    tree.apply(&path("a"), Some(replacement.clone())).unwrap();
    assert_eq!(tree.manifest[&path("a")], replacement);
    assert_eq!(tree.manifest[&path("b")].hardlink, None);
    assert_eq!(tree.manifest[&path("c")].hardlink, Some(path("b")));
    assert_eq!(
        tree.groups[&path("b")],
        BTreeSet::from([path("b"), path("c")])
    );
    let rebuilt = MutationTree::new(tree.manifest.clone());
    assert_eq!(tree.groups, rebuilt.groups);
    tree.apply(&path("c"), Some(entry(None))).unwrap();
    assert!(tree.groups.is_empty());
    assert!(tree.manifest.values().all(|entry| entry.hardlink.is_none()));
}
