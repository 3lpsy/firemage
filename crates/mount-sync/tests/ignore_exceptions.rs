mod support;

use firemage_mount_sync::{Coordinator, Endpoint, FilteredEndpoint};
use firemage_mount_types::{
    ConflictPolicy, Direction, Entry, Limits, Manifest, MountFilter, RelativePath,
};
use std::io::{self, Read, Write};
use support::{Memory, directory_entry, file_entry, path};

const ZIP: &str = "ios/build/device-testing.zip";
const EXCEPTION: &str = "!ios/build/device-testing.zip";

fn filter(ignore: &[&str]) -> MountFilter {
    MountFilter {
        ignore: ignore.iter().map(|value| (*value).into()).collect(),
        ..MountFilter::default()
    }
}

fn wrap<E: Endpoint>(inner: E, filter: &MountFilter) -> FilteredEndpoint<E> {
    FilteredEndpoint::with_filters(inner, &filter.include, &filter.ignore).unwrap()
}

fn rewrap<E: Endpoint + Default>(endpoint: &mut FilteredEndpoint<E>, filter: &MountFilter) {
    *endpoint = wrap(std::mem::take(endpoint.inner_mut()), filter);
}

fn open(state: &std::path::Path, filter: &MountFilter) -> Coordinator {
    let mut coordinator =
        Coordinator::open(state, Limits::default(), ConflictPolicy::HostWins).unwrap();
    coordinator.update_filters(filter).unwrap();
    coordinator
}

fn delete(memory: &mut Memory, name: &str) {
    memory.manifest.remove(&path(name));
    memory.contents.remove(&path(name));
}

fn source() -> Memory {
    Memory::with_identity("source")
        .directory("ios")
        .directory("ios/build")
        .file(ZIP, b"archive")
        .file("ios/build/private", b"private")
        .file("kept", b"kept")
}

#[test]
fn exception_exposes_structural_parents_and_denies_hidden_direct_operations() {
    let selected = filter(&["ios/build", EXCEPTION]);
    let mut endpoint = wrap(
        source()
            .directory("ios/build/cache")
            .file("ios/build/cache/object", b"cache"),
        &selected,
    );
    let manifest = endpoint.scan().unwrap();
    assert_eq!(
        manifest.keys().cloned().collect::<Vec<_>>(),
        [path("ios"), path("ios/build"), path(ZIP), path("kept")]
    );
    assert!(endpoint.retained_directories().contains(&path("ios/build")));
    let mut bytes = Vec::new();
    endpoint
        .read(&path(ZIP), &file_entry(b"archive"), &mut bytes)
        .unwrap();
    assert_eq!(bytes, b"archive");

    let private = file_entry(b"private");
    assert!(
        endpoint
            .read(&path("ios/build/private"), &private, &mut Vec::new())
            .is_err()
    );
    assert!(
        endpoint
            .remove(&path("ios/build/private"), &private)
            .is_err()
    );
    assert!(
        endpoint
            .apply(
                &path("ios/build/new"),
                None,
                &private,
                &mut b"private".as_slice()
            )
            .is_err()
    );
    assert!(
        endpoint
            .apply(
                &path("ios/build/cache"),
                Some(&directory_entry()),
                &directory_entry(),
                &mut io::empty()
            )
            .is_err()
    );
    assert_eq!(
        endpoint.inner_mut().content("ios/build/private"),
        Some(b"private".as_slice())
    );

    let mut empty = wrap(Memory::default().directory("ios"), &selected);
    empty
        .apply(
            &path("ios/build"),
            None,
            &directory_entry(),
            &mut io::empty(),
        )
        .unwrap();
    empty
        .apply(
            &path(ZIP),
            None,
            &file_entry(b"archive"),
            &mut b"archive".as_slice(),
        )
        .unwrap();
    empty.remove(&path(ZIP), &file_entry(b"archive")).unwrap();
    empty
        .remove(&path("ios/build"), &directory_entry())
        .unwrap();
    assert!(!empty.inner_mut().has("ios/build"));
}

#[test]
fn removing_or_reordering_exception_forgets_hidden_deletions_across_reopen() {
    for hidden in [filter(&["ios/build"]), filter(&[EXCEPTION, "ios/build"])] {
        let state = tempfile::tempdir().unwrap();
        let selected = filter(&["ios/build", EXCEPTION]);
        let mut coordinator = open(state.path(), &selected);
        let mut source = wrap(source(), &selected);
        let mut guest = wrap(Memory::with_identity("guest"), &selected);
        coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap();
        assert_eq!(guest.inner_mut().content(ZIP), Some(b"archive".as_slice()));
        assert!(!guest.inner_mut().has("ios/build/private"));

        coordinator.update_filters(&hidden).unwrap();
        rewrap(&mut source, &hidden);
        rewrap(&mut guest, &hidden);
        drop(coordinator);
        let mut coordinator = open(state.path(), &hidden);
        assert!(!source.scan().unwrap().contains_key(&path(ZIP)));
        delete(source.inner_mut(), ZIP);
        guest.inner_mut().write(ZIP, b"edited while hidden");
        delete(guest.inner_mut(), "kept");
        coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap();
        assert!(!source.inner_mut().has(ZIP));
        assert!(!source.inner_mut().has("kept"));
        assert_eq!(
            guest.inner_mut().content(ZIP),
            Some(b"edited while hidden".as_slice())
        );

        coordinator.update_filters(&selected).unwrap();
        rewrap(&mut source, &selected);
        rewrap(&mut guest, &selected);
        drop(coordinator);
        let mut coordinator = open(state.path(), &selected);
        coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .unwrap();
        assert_eq!(
            source.inner_mut().content(ZIP),
            Some(b"edited while hidden".as_slice())
        );
        assert_eq!(
            guest.inner_mut().content(ZIP),
            Some(b"edited while hidden".as_slice())
        );
        assert!(!source.inner_mut().has("kept"));
        assert!(!guest.inner_mut().has("kept"));
        assert_eq!(
            source.inner_mut().content("ios/build/private"),
            Some(b"private".as_slice())
        );
        assert!(!guest.inner_mut().has("ios/build/private"));
    }
}

#[derive(Default)]
struct LostAck {
    inner: Memory,
    lose_ack: bool,
}

impl Endpoint for LostAck {
    fn tree_identity(&self) -> Option<&str> {
        self.inner.tree_identity()
    }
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
        entry_path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        let applied = self.inner.apply(entry_path, expected, desired, input)?;
        if self.lose_ack && entry_path == &path(ZIP) {
            self.lose_ack = false;
            return Err(io::Error::other("lost archive apply acknowledgment"));
        }
        Ok(applied)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.inner.remove(path, expected)
    }
}

#[test]
fn exception_change_drops_hidden_uncertainty_and_keeps_unrelated_accepted_prefix() {
    let state = tempfile::tempdir().unwrap();
    let selected = filter(&["ios/build", EXCEPTION]);
    let hidden = filter(&["ios/build"]);
    let mut coordinator = open(state.path(), &selected);
    let mut source = wrap(source(), &selected);
    let mut guest = wrap(
        LostAck {
            inner: Memory::with_identity("guest"),
            lose_ack: false,
        },
        &selected,
    );
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();

    // Replacements retain individual acknowledgments instead of taking the new-file batch path.
    source.inner_mut().write("kept", b"accepted host edit");
    source.inner_mut().write(ZIP, b"uncertain host edit");
    guest.inner_mut().lose_ack = true;
    assert!(
        coordinator
            .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
            .is_err()
    );
    assert_eq!(
        guest.inner_mut().inner.content("kept"),
        Some(b"accepted host edit".as_slice())
    );
    assert_eq!(
        guest.inner_mut().inner.content(ZIP),
        Some(b"uncertain host edit".as_slice())
    );

    coordinator.update_filters(&hidden).unwrap();
    rewrap(&mut source, &hidden);
    rewrap(&mut guest, &hidden);
    guest
        .inner_mut()
        .inner
        .write("kept", b"guest after accepted copy");
    guest
        .inner_mut()
        .inner
        .write(ZIP, b"guest after uncertain copy");
    delete(source.inner_mut(), ZIP);
    drop(coordinator);
    let mut coordinator = open(state.path(), &hidden);
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        source.inner_mut().content("kept"),
        Some(b"guest after accepted copy".as_slice())
    );
    assert!(!source.inner_mut().has(ZIP));

    coordinator.update_filters(&selected).unwrap();
    rewrap(&mut source, &selected);
    rewrap(&mut guest, &selected);
    drop(coordinator);
    let mut coordinator = open(state.path(), &selected);
    coordinator
        .synchronize("vm", &mut source, &mut guest, Direction::Bidirectional)
        .unwrap();
    assert_eq!(
        source.inner_mut().content(ZIP),
        Some(b"guest after uncertain copy".as_slice())
    );
    assert_eq!(
        guest.inner_mut().inner.content(ZIP),
        Some(b"guest after uncertain copy".as_slice())
    );
    assert_eq!(
        source.inner_mut().content("kept"),
        Some(b"guest after accepted copy".as_slice())
    );
    assert_eq!(
        guest.inner_mut().inner.content("kept"),
        Some(b"guest after accepted copy".as_slice())
    );
}
