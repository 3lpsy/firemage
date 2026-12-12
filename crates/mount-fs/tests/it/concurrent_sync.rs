use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, Limits, Manifest, Permissions, RelativePath,
};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug)]
enum Change {
    Edit,
    Create,
    Delete,
    Mode,
}

struct ReactiveEndpoint {
    inner: FilesystemEndpoint,
    directory: PathBuf,
    reaction: Option<Change>,
}

impl Endpoint for ReactiveEndpoint {
    fn scan(&mut self) -> io::Result<Manifest> {
        self.inner.scan()
    }

    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.inner.read(path, expected, output)
    }

    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        let committed = self.inner.apply(path, expected, desired, input)?;
        if path.as_bytes() == b"z-trigger"
            && let Some(change) = self.reaction.take()
        {
            let reply = self.directory.join("reply");
            match change {
                Change::Edit | Change::Create => std::fs::write(reply, b"reaction")?,
                Change::Delete => std::fs::remove_file(reply)?,
                Change::Mode => {
                    std::fs::set_permissions(reply, std::fs::Permissions::from_mode(0o640))?
                }
            }
        }
        Ok(committed)
    }

    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}

fn concurrent_change(guest_reacts: bool, change: Change, trigger: &[u8]) {
    let root = tempfile::tempdir().unwrap();
    let paths = [root.path().join("source"), root.path().join("guest")];
    for path in &paths {
        std::fs::create_dir(path).unwrap();
        std::fs::write(path.join("z-trigger"), b"initial").unwrap();
        if !matches!(change, Change::Create) {
            std::fs::write(path.join("reply"), b"initial").unwrap();
            std::fs::set_permissions(path.join("reply"), std::fs::Permissions::from_mode(0o600))
                .unwrap();
        }
    }
    let mut endpoints: Vec<_> = paths
        .iter()
        .map(|path| ReactiveEndpoint {
            inner: FilesystemEndpoint::open(
                path,
                Limits::default(),
                Permissions {
                    file_mode: 0o640,
                    ..Permissions::default()
                },
            )
            .unwrap(),
            directory: path.clone(),
            reaction: None,
        })
        .collect();
    let mut guest = endpoints.pop().unwrap();
    let mut source = endpoints.pop().unwrap();
    let mut coordinator = Coordinator::open(
        &root.path().join("state"),
        Limits::default(),
        ConflictPolicy::HostWins,
    )
    .unwrap();
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    if guest_reacts {
        guest.reaction = Some(change);
        std::fs::write(paths[0].join("z-trigger"), trigger).unwrap();
    } else {
        source.reaction = Some(change);
        std::fs::write(paths[1].join("z-trigger"), trigger).unwrap();
    }
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert!(
        source.reaction.is_none() && guest.reaction.is_none(),
        "guest_reacts={guest_reacts}, change={change:?}, trigger_bytes={}",
        trigger.len()
    );
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    for path in paths {
        assert_eq!(std::fs::read(path.join("z-trigger")).unwrap(), trigger);
        match change {
            Change::Edit | Change::Create => {
                assert_eq!(std::fs::read(path.join("reply")).unwrap(), b"reaction")
            }
            Change::Delete => assert!(!path.join("reply").exists()),
            Change::Mode => assert_eq!(
                std::fs::metadata(path.join("reply"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o640
            ),
        }
    }
    let revision = coordinator.revision();
    assert_eq!(
        coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap(),
        revision
    );
}

#[test]
fn guest_reactions_during_apply_remain_unsynchronized_until_next_pass() {
    for trigger in [b"updated-length-change".as_slice(), b"updated".as_slice()] {
        for change in [Change::Edit, Change::Create, Change::Delete, Change::Mode] {
            concurrent_change(true, change, trigger);
        }
    }
}

#[test]
fn source_reactions_during_apply_remain_unsynchronized_until_next_pass() {
    for trigger in [b"updated-length-change".as_slice(), b"updated".as_slice()] {
        for change in [Change::Edit, Change::Create, Change::Delete, Change::Mode] {
            concurrent_change(false, change, trigger);
        }
    }
}
