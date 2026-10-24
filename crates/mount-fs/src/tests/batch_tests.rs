use super::*;
use firemage_mount_sync::{Endpoint, EndpointErrorKind, OperationContext, endpoint_error_kind};
use firemage_mount_types::{Entry, EntryKind, Limits, Permissions};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicUsize, Ordering};

fn scratch(parent: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(parent)
        .unwrap()
        .map(|row| row.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .as_encoded_bytes()
                .starts_with(b".firemage-stage-")
        })
        .collect()
}

fn entries() -> Vec<BatchEntry> {
    ["parent/one", "parent/two"]
        .into_iter()
        .map(|name| BatchEntry {
            path: RelativePath::new(name.as_bytes()).unwrap(),
            desired: Entry {
                kind: EntryKind::File {
                    size: 4,
                    digest: Sha256::digest(b"data").into(),
                },
                mode: 0o755,
                modified_ns: None,
                xattrs: Default::default(),
                hardlink: None,
            },
        })
        .collect()
}
struct Input<F>(F);
impl<F: FnMut(usize, &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>) -> io::Result<Entry>>
    BatchInput for Input<F>
{
    fn with_reader(
        &mut self,
        index: usize,
        consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
    ) -> io::Result<Entry> {
        (self.0)(index, consume)
    }
}
fn endpoint(root: &std::path::Path) -> (FilesystemEndpoint, OperationContext) {
    std::fs::create_dir(root.join("parent")).unwrap();
    let mut endpoint =
        FilesystemEndpoint::open(root, Limits::default(), Permissions::default()).unwrap();
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    endpoint.set_operation_context(Some(context.clone()));
    (endpoint, context)
}
fn payload(
    _: usize,
    consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
) -> io::Result<Entry> {
    consume(&mut &b"data"[..])
}

#[test]
fn creates_siblings_with_one_acknowledged_parent_barrier() {
    let root = tempfile::tempdir().unwrap();
    let (mut endpoint, context) = endpoint(root.path());
    let prepared = AtomicUsize::new(0);
    let flushes = AtomicUsize::new(0);
    let mut identity = None;
    let mut input = Input(
        |index, consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>| {
            let paths = scratch(&root.path().join("parent"));
            assert_eq!(paths.len(), 1);
            let metadata = std::fs::metadata(&paths[0])?;
            let current = (paths[0].clone(), metadata.dev(), metadata.ino());
            if let Some(previous) = &identity {
                assert_eq!(&current, previous);
            } else {
                identity = Some(current);
            }
            assert_eq!(std::fs::read_dir(&paths[0])?.count(), 2);
            assert!(!root.path().join("parent/one").exists());
            assert!(!root.path().join("parent/two").exists());
            assert_eq!(flushes.load(Ordering::SeqCst), 0);
            let result = consume(&mut &b"data"[..])?;
            assert_eq!(
                std::fs::read(paths[0].join(format!("slot-{index:02}")))?,
                b"data"
            );
            assert_eq!(
                std::fs::metadata(paths[0].join(format!("slot-{index:02}")))?.mode() & 0o777,
                0o755
            );
            prepared.fetch_add(1, Ordering::SeqCst);
            Ok(result)
        },
    );
    let outcome = endpoint
        .apply_entries_with_hooks(
            &entries(),
            &mut input,
            &|_, fd| {
                assert_eq!(prepared.load(Ordering::SeqCst), 2);
                assert!(!root.path().join("parent/one").exists());
                assert!(!root.path().join("parent/two").exists());
                flushes.fetch_add(1, Ordering::SeqCst);
                sys::sync(fd)
            },
            &mut |_| {
                assert_eq!(flushes.load(Ordering::SeqCst), 2);
                Ok(())
            },
            |fd| {
                assert!(scratch(&root.path().join("parent")).is_empty());
                assert_eq!(std::fs::read_dir(root.path().join("parent"))?.count(), 2);
                sys::sync(fd)
            },
        )
        .unwrap();
    assert_eq!(flushes.load(Ordering::SeqCst), 2);
    assert_eq!(outcome.parent_flushes, Some(1));
    assert_eq!(outcome.entries.len(), 2);
    assert!(outcome.entries.iter().all(|entry| entry.mode == 0o755));
    for name in ["one", "two"] {
        assert_eq!(
            std::fs::read(root.path().join("parent").join(name)).unwrap(),
            b"data"
        );
    }
    let metrics = context.activity().unwrap().metrics;
    assert_eq!(metrics.destination_batch_operations, 2);
    assert_eq!(metrics.destination_batch_parent_flushes, 1);
}

#[test]
fn final_flush_failure_leaves_visible_files_unacknowledged_and_scannable() {
    let root = tempfile::tempdir().unwrap();
    let (mut endpoint, context) = endpoint(root.path());
    let error = endpoint
        .apply_entries_with_flush(&entries(), &mut Input(payload), |_| {
            Err(io::Error::from_raw_os_error(libc::EIO))
        })
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EIO));
    assert!(scratch(&root.path().join("parent")).is_empty());
    assert_eq!(
        context
            .activity()
            .unwrap()
            .metrics
            .destination_batch_operations,
        0
    );
    drop(endpoint);
    let mut recovered =
        FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default()).unwrap();
    let manifest = recovered.scan().unwrap();
    for entry in entries() {
        assert_eq!(manifest[&entry.path].kind, entry.desired.kind);
    }
}

#[test]
fn parent_replacement_before_next_effect_or_final_flush_never_acknowledges() {
    for after_last in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (mut endpoint, context) = endpoint(root.path());
        let replace = || -> io::Result<()> {
            std::fs::rename(root.path().join("parent"), root.path().join("retired"))?;
            std::fs::create_dir(root.path().join("parent"))
        };
        let error = endpoint
            .apply_entries_with_hooks(
                &entries(),
                &mut Input(payload),
                &|_, fd| sys::sync(fd),
                &mut |index| {
                    if !after_last && index == 1 {
                        replace()?;
                    }
                    Ok(())
                },
                |fd| {
                    if after_last {
                        replace()?;
                    }
                    sys::sync(fd)
                },
            )
            .unwrap_err();
        assert_eq!(
            endpoint_error_kind(&error),
            Some(EndpointErrorKind::Changed)
        );
        assert_eq!(
            std::fs::read_dir(root.path().join("parent"))
                .unwrap()
                .count(),
            0
        );
        assert_eq!(
            context
                .activity()
                .unwrap()
                .metrics
                .destination_batch_parent_flushes,
            0
        );
        assert_eq!(
            std::fs::read_dir(root.path().join("retired"))
                .unwrap()
                .count(),
            if after_last { 2 } else { 1 }
        );
        assert!(scratch(&root.path().join("retired")).is_empty());
    }
}

#[test]
fn preflight_rejects_filtered_or_existing_later_paths_before_reading_any_input() {
    for existing in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (mut endpoint, _) = endpoint(root.path());
        if existing {
            std::fs::write(root.path().join("parent/two"), b"user").unwrap();
        } else {
            endpoint = endpoint.with_ignores(&["two".into()]).unwrap();
        }
        let mut input = Input(|_, _: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>| {
            panic!("rejected batch consumed input")
        });
        assert!(endpoint.apply_batch(&entries(), &mut input).is_err());
        assert!(scratch(&root.path().join("parent")).is_empty());
        assert!(!root.path().join("parent/one").exists());
        if existing {
            assert_eq!(
                std::fs::read(root.path().join("parent/two")).unwrap(),
                b"user"
            );
        }
    }
}

#[test]
fn concurrent_creation_bad_content_and_cancellation_before_publish_leave_no_prefix() {
    for failure in ["competing", "digest", "partial", "cancel"] {
        let root = tempfile::tempdir().unwrap();
        let (mut endpoint, context) = endpoint(root.path());
        let mut input = Input(
            |index, consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>| {
                if index == 1 {
                    match failure {
                        "competing" => std::fs::write(root.path().join("parent/two"), b"user")?,
                        "cancel" => context.cancel(),
                        _ => {}
                    }
                }
                let bytes = match (index, failure) {
                    (1, "digest") => &b"bad!"[..],
                    (1, "partial") => &b"da"[..],
                    _ => &b"data"[..],
                };
                consume(&mut &bytes[..])
            },
        );
        assert!(endpoint.apply_batch(&entries(), &mut input).is_err());
        assert!(scratch(&root.path().join("parent")).is_empty());
        assert!(!root.path().join("parent/one").exists());
        if failure == "competing" {
            assert_eq!(
                std::fs::read(root.path().join("parent/two")).unwrap(),
                b"user"
            );
        } else {
            assert!(!root.path().join("parent/two").exists());
        }
        assert_eq!(
            context
                .activity()
                .unwrap()
                .metrics
                .destination_batch_operations,
            0
        );
    }
}

#[path = "prepared_batch_tests.rs"]
mod prepared;
