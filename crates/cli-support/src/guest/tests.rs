use super::walk;
use firemage_wire::{GuestDirectory, GuestFileEntry, GuestFileKind};

fn entry(inode: u32, name: &str, kind: GuestFileKind) -> GuestFileEntry {
    GuestFileEntry {
        inode,
        name: name.into(),
        kind,
        size_bytes: None,
        uid: 0,
        gid: 0,
        mode: 0o644,
    }
}
fn image() -> Vec<GuestDirectory> {
    let dir = |inode, entries| GuestDirectory {
        inode,
        entries,
        max_file_bytes: 1,
    };
    vec![
        dir(
            2,
            vec![
                entry(12, "firemage", GuestFileKind::Directory),
                entry(13, "etc.txt", GuestFileKind::File),
            ],
        ),
        dir(12, vec![entry(14, "output", GuestFileKind::Directory)]),
        dir(
            14,
            vec![
                entry(15, "result", GuestFileKind::File),
                entry(16, "link", GuestFileKind::Symlink),
            ],
        ),
    ]
}

#[tokio::test]
async fn walker_resolves_paths_and_refuses_non_directories() {
    let image = image();
    let lookup = |inode: u32| {
        let found = image.iter().find(|d| d.inode == inode).cloned();
        async move { found.ok_or_else(|| anyhow::anyhow!("no such directory")) }
    };
    assert_eq!(
        walk(lookup, "firemage/output/result")
            .await
            .unwrap()
            .unwrap()
            .inode,
        15
    );
    assert_eq!(walk(lookup, "etc.txt").await.unwrap().unwrap().inode, 13);
    assert!(
        walk(lookup, "firemage/output/missing")
            .await
            .unwrap()
            .is_none()
    );
    assert!(walk(lookup, "nope/result").await.unwrap().is_none());
    assert!(walk(lookup, "etc.txt/child").await.is_err());
    assert!(walk(lookup, "../etc").await.is_err());
    assert!(walk(lookup, "/etc").await.is_err());
}
