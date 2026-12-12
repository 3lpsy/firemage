#![allow(unsafe_code)]
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint};
use firemage_mount_types::{ConflictPolicy, Direction, Limits, Permissions, RelativePath};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixListener;
use std::path::Path;

fn endpoint(path: &Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(path, Limits::default(), Permissions::default()).unwrap()
}
fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes()).unwrap()
}
fn sync(c: &mut Coordinator, s: &mut FilesystemEndpoint, g: &mut FilesystemEndpoint) {
    c.synchronize("vm", s, g, Direction::Bidirectional).unwrap();
}

#[test]
fn scan_skips_sockets_and_fifos_and_keeps_regular_files() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("dir")).unwrap();
    std::fs::write(root.path().join("dir/kept"), b"kept").unwrap();
    std::fs::write(root.path().join("top"), b"top").unwrap();
    let _agent = UnixListener::bind(root.path().join("dir/agent.sock")).unwrap();
    let fifo =
        std::ffi::CString::new(root.path().join("pipe").as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let mut fs = endpoint(root.path());
    let manifest = fs.scan().unwrap();
    let paths: Vec<_> = manifest.into_keys().collect();
    assert_eq!(paths, [path("dir"), path("dir/kept"), path("top")]);
    assert_eq!(fs.skipped(), [path("dir/agent.sock"), path("pipe")]);
}

#[test]
fn guest_sockets_neither_abort_sync_nor_delete_host_files() {
    let root = tempfile::tempdir().unwrap();
    let (source, guest) = (root.path().join("source"), root.path().join("guest"));
    std::fs::create_dir_all(source.join("cache")).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("notes"), b"notes").unwrap();
    std::fs::write(source.join("cache/data"), b"data").unwrap();
    let (mut s, mut g) = (endpoint(&source), endpoint(&guest));
    let state = root.path().join("state");
    let mut c = Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    sync(&mut c, &mut s, &mut g);
    assert_eq!(std::fs::read(guest.join("cache/data")).unwrap(), b"data");
    // A session replaces a synced file and directory with sockets and binds a fresh one.
    std::fs::remove_file(guest.join("notes")).unwrap();
    std::fs::remove_dir_all(guest.join("cache")).unwrap();
    let notes = UnixListener::bind(guest.join("notes")).unwrap();
    let _cache = UnixListener::bind(guest.join("cache")).unwrap();
    let _agent = UnixListener::bind(guest.join("agent.sock")).unwrap();
    std::fs::write(source.join("agent.sock"), b"host").unwrap();
    std::fs::write(source.join("next"), b"next").unwrap();
    sync(&mut c, &mut s, &mut g);
    assert_eq!(std::fs::read(source.join("notes")).unwrap(), b"notes");
    assert_eq!(std::fs::read(source.join("cache/data")).unwrap(), b"data");
    assert_eq!(std::fs::read(guest.join("next")).unwrap(), b"next");
    let agent = std::fs::symlink_metadata(guest.join("agent.sock")).unwrap();
    assert!(agent.file_type().is_socket());
    // Removing a socket later is not a deletion either.
    drop(notes);
    std::fs::remove_file(guest.join("notes")).unwrap();
    sync(&mut c, &mut s, &mut g);
    assert_eq!(std::fs::read(source.join("notes")).unwrap(), b"notes");
}

#[test]
fn a_socket_that_replaced_a_file_is_no_deletion_once_removed() {
    let root = tempfile::tempdir().unwrap();
    let (source, guest) = (root.path().join("source"), root.path().join("guest"));
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("notes"), b"notes").unwrap();
    let (mut s, mut g) = (endpoint(&source), endpoint(&guest));
    let state = root.path().join("state");
    let mut c = Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    sync(&mut c, &mut s, &mut g);
    // With nothing to apply, the baseline must still forget the guest copy.
    std::fs::remove_file(guest.join("notes")).unwrap();
    let notes = UnixListener::bind(guest.join("notes")).unwrap();
    sync(&mut c, &mut s, &mut g);
    drop(notes);
    std::fs::remove_file(guest.join("notes")).unwrap();
    sync(&mut c, &mut s, &mut g);
    assert_eq!(std::fs::read(source.join("notes")).unwrap(), b"notes");
}

#[test]
fn followers_of_a_skipped_hardlink_leader_still_synchronize() {
    let root = tempfile::tempdir().unwrap();
    let (source, guest) = (root.path().join("source"), root.path().join("guest"));
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("a"), b"shared").unwrap();
    std::fs::hard_link(source.join("a"), source.join("b")).unwrap();
    let leader = UnixListener::bind(guest.join("a")).unwrap();
    let (mut s, mut g) = (endpoint(&source), endpoint(&guest));
    let state = root.path().join("state");
    let mut c = Coordinator::open(&state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    sync(&mut c, &mut s, &mut g);
    assert_eq!(std::fs::read(guest.join("b")).unwrap(), b"shared");
    let inode = |name| std::fs::metadata(source.join(name)).unwrap().ino();
    assert_eq!(inode("a"), inode("b"));
    // The guest still lacks the group's leader once the socket is gone.
    drop(leader);
    std::fs::remove_file(guest.join("a")).unwrap();
    std::fs::write(source.join("next"), b"next").unwrap();
    sync(&mut c, &mut s, &mut g);
    assert_eq!(std::fs::read(guest.join("next")).unwrap(), b"next");
}

#[test]
fn a_directory_kept_by_a_host_socket_never_costs_the_guest_its_file() {
    let root = tempfile::tempdir().unwrap();
    let (source, guest) = (root.path().join("source"), root.path().join("guest"));
    std::fs::create_dir_all(source.join("d")).unwrap();
    std::fs::create_dir(&guest).unwrap();
    std::fs::write(source.join("d/f"), b"f").unwrap();
    let (mut s, mut g) = (endpoint(&source), endpoint(&guest));
    let state = root.path().join("state");
    let mut c = Coordinator::open(&state, Limits::default(), ConflictPolicy::VmWins).unwrap();
    sync(&mut c, &mut s, &mut g);
    // The guest's file wins a tree conflict, but a host socket keeps the host directory.
    let _socket = UnixListener::bind(source.join("d/sock")).unwrap();
    std::fs::remove_dir_all(guest.join("d")).unwrap();
    std::fs::write(guest.join("d"), b"guest").unwrap();
    std::fs::write(source.join("d/f"), b"host").unwrap();
    sync(&mut c, &mut s, &mut g);
    assert!(source.join("d").is_dir());
    // A later unrelated change must not replace the guest's file with the kept directory.
    std::fs::write(source.join("next"), b"next").unwrap();
    sync(&mut c, &mut s, &mut g);
    assert_eq!(std::fs::read(guest.join("d")).unwrap(), b"guest");
    assert_eq!(std::fs::read(guest.join("next")).unwrap(), b"next");
}
