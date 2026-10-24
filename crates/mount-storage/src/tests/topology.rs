use super::*;
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint, SourceTopology};
use firemage_mount_types::{ConflictPolicy, Direction, Manifest, Permissions};
use std::{
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
};

struct Interrupted {
    inner: S3Endpoint,
    fail_next_apply: bool,
}
impl Endpoint for Interrupted {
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
        if std::mem::take(&mut self.fail_next_apply) {
            return Err(io::Error::other("interrupted after leader deletion"));
        }
        self.inner.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}

#[tokio::test]
async fn s3_leader_deletion_preserves_links_through_passes_and_interruption() {
    for interrupted in [false, true] {
        let (mut storage, server) = storage().await;
        storage.ensure_namespace().await.unwrap();
        storage.verify_capabilities().await.unwrap();
        tokio::task::spawn_blocking(move || {
            let root = tempfile::tempdir().unwrap();
            let guest = root.path().join("guest");
            std::fs::create_dir(&guest).unwrap();
            std::fs::write(guest.join("a"), b"shared").unwrap();
            std::fs::hard_link(guest.join("a"), guest.join("b")).unwrap();
            std::fs::hard_link(guest.join("a"), guest.join("c")).unwrap();
            let mut vm =
                FilesystemEndpoint::open(&guest, Limits::default(), Permissions::default())
                    .unwrap()
                    .with_root_identity()
                    .unwrap();
            let mut source = Interrupted {
                inner: S3Endpoint::new(storage).unwrap(),
                fail_next_apply: false,
            };
            let state = root.path().join("state");
            let open = || {
                let mut coordinator =
                    Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
                coordinator.set_source_topology(SourceTopology::Objects);
                coordinator
            };
            let mut coordinator = open();
            coordinator
                .synchronize("vm", &mut source, &mut vm, Direction::Bidirectional)
                .unwrap();
            assert_eq!(source.scan().unwrap(), vm.scan().unwrap());
            std::fs::remove_file(guest.join("a")).unwrap();
            source.fail_next_apply = interrupted;
            let result =
                coordinator.synchronize("vm", &mut source, &mut vm, Direction::Bidirectional);
            if interrupted {
                assert!(
                    result.is_err(),
                    "the plan must include explicit follower repairs"
                );
                assert!(
                    !source
                        .scan()
                        .unwrap()
                        .contains_key(&RelativePath::new(b"a").unwrap())
                );
            } else {
                result.unwrap();
                assert_eq!(source.scan().unwrap(), vm.scan().unwrap());
            }
            drop(coordinator);
            let mut coordinator = open();
            for _ in 0..2 {
                coordinator
                    .synchronize("vm", &mut source, &mut vm, Direction::Bidirectional)
                    .unwrap();
                assert_eq!(source.scan().unwrap(), vm.scan().unwrap());
                assert_eq!(
                    std::fs::metadata(guest.join("b")).unwrap().ino(),
                    std::fs::metadata(guest.join("c")).unwrap().ino()
                );
            }
            std::fs::write(guest.join("b"), b"updated").unwrap();
            assert_eq!(std::fs::read(guest.join("c")).unwrap(), b"updated");
            coordinator
                .synchronize("vm", &mut source, &mut vm, Direction::Bidirectional)
                .unwrap();
            assert_eq!(source.scan().unwrap(), vm.scan().unwrap());
        })
        .await
        .unwrap();
        server.abort();
    }
}
