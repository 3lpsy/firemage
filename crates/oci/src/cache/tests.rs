use super::{Cache, Footprint, Source, footprint};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn source(repository: &str) -> Source {
    Source::new(
        &"https://registry.example/".parse().unwrap(),
        repository,
        None,
    )
}

fn blob(root: &Path, bytes: &[u8]) -> PathBuf {
    root.join("blobs/sha256").join(&digest(bytes)[7..])
}

fn set_modified(path: &Path, seconds: u64) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

#[tokio::test]
async fn store_verifies_publishes_privately_and_marks_only_its_source() {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::open(root.path(), 1024).unwrap();
    let slot = cache
        .slot(&source("team/a"), &digest(b"doc"))
        .await
        .unwrap();
    assert!(slot.store(b"other").await.is_err());
    assert!(!blob(root.path(), b"doc").exists());
    slot.store(b"doc").await.unwrap();
    slot.store(b"doc").await.unwrap();
    let mode = blob(root.path(), b"doc")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(slot.document(1024).unwrap().as_deref(), Some(&b"doc"[..]));
    assert!(
        slot.document(2).unwrap().is_none(),
        "an oversized blob is never read"
    );
    drop(slot);
    let anchored = Source::new(
        &"https://registry.example/".parse().unwrap(),
        "team/a",
        Some("pem"),
    );
    for other in [source("team/b"), anchored] {
        let slot = cache.slot(&other, &digest(b"doc")).await.unwrap();
        assert!(slot.document(1024).unwrap().is_none());
        slot.store(b"doc").await.unwrap();
        assert!(slot.document(1024).unwrap().is_some());
    }
}

#[tokio::test]
async fn reopening_sweeps_abandoned_downloads() {
    let root = tempfile::tempdir().unwrap();
    let blobs = root.path().join("blobs/sha256");
    let cache = Cache::open(root.path(), 0).unwrap();
    let slot = cache.slot(&source("team/a"), &digest(b"x")).await.unwrap();
    slot.temporary().unwrap().keep().unwrap();
    drop((slot, cache));
    assert_eq!(std::fs::read_dir(&blobs).unwrap().count(), 1);
    Cache::open(root.path(), 0).unwrap();
    assert_eq!(std::fs::read_dir(&blobs).unwrap().count(), 0);
}

type Gate = (
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
);

// Checks the cache and "downloads" on a miss; a gate holds the slot until released.
async fn fetch_once(cache: Cache, fetches: Arc<AtomicUsize>, gate: Option<Gate>) {
    let slot = cache
        .slot(&source("team/a"), &digest(b"doc"))
        .await
        .unwrap();
    if let Some((held, release)) = gate {
        held.send(()).unwrap();
        release.await.unwrap();
    }
    if slot.document(1024).unwrap().is_none() {
        fetches.fetch_add(1, Ordering::SeqCst);
        slot.store(b"doc").await.unwrap();
    }
}

#[tokio::test]
async fn one_source_downloads_a_digest_once_while_another_pull_waits() {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::open(root.path(), 1024).unwrap();
    let fetches = Arc::new(AtomicUsize::new(0));
    let (held, holding) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let gate = Some((held, released));
    let first = tokio::spawn(fetch_once(cache.clone(), fetches.clone(), gate));
    holding.await.unwrap();
    let second = tokio::spawn(fetch_once(cache.clone(), fetches.clone(), None));
    tokio::time::sleep(Duration::from_millis(50)).await;
    release.send(()).unwrap();
    first.await.unwrap();
    second.await.unwrap();
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn prune_evicts_least_recently_used_unleased_blobs_and_their_markers() {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::open(root.path(), 10).unwrap();
    let blobs: [&[u8]; 4] = [b"aaaa", b"bbbb", b"cccc", b"dddd"];
    for (age, bytes) in blobs.iter().enumerate() {
        let slot = cache.slot(&source("team/a"), &digest(bytes)).await.unwrap();
        slot.store(bytes).await.unwrap();
        set_modified(&blob(root.path(), bytes), 1000 * (age as u64 + 1));
    }
    let oldest = cache.lease(&digest(b"aaaa"));
    let pruned = cache.prune(false).unwrap();
    assert_eq!((pruned.removed_blobs, pruned.remaining_bytes), (2, 8));
    let kept: Vec<_> = blobs
        .iter()
        .map(|b| blob(root.path(), b).exists())
        .collect();
    assert_eq!(kept, [true, false, false, true]);
    let usage = cache.usage().unwrap();
    assert_eq!(
        (usage.used_bytes, usage.blobs, usage.sources.len()),
        (8, 2, 1)
    );
    assert_eq!(usage.sources[0].name, "registry.example/team/a");
    assert_eq!(usage.sources[0].blobs, 2);
    let newest = cache.lease(&digest(b"dddd"));
    drop(oldest);
    let pruned = cache.prune(true).unwrap();
    assert_eq!((pruned.removed_blobs, pruned.remaining_bytes), (1, 4));
    assert!(blob(root.path(), b"dddd").exists());
    drop(newest);
    cache.prune(true).unwrap();
    assert_eq!(cache.usage().unwrap().blobs, 0);
    let sources = root.path().join("sources");
    assert_eq!(std::fs::read_dir(sources).unwrap().count(), 0);
}

#[tokio::test]
async fn corrupt_blobs_are_evicted_on_read_and_a_size_mismatch_is_only_a_miss() {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::open(root.path(), 1024).unwrap();
    for (bytes, is_layer) in [(&b"document"[..], false), (&b"layer!"[..], true)] {
        let slot = cache.slot(&source("team/a"), &digest(bytes)).await.unwrap();
        slot.store(bytes).await.unwrap();
        let size = bytes.len() as u64;
        if is_layer {
            assert!(slot.layer(size).await.unwrap().is_some());
            assert!(slot.layer(size - 1).await.unwrap().is_none());
            assert!(blob(root.path(), bytes).exists());
        }
        std::fs::write(blob(root.path(), bytes), vec![b'x'; bytes.len()]).unwrap();
        if is_layer {
            assert!(slot.layer(size).await.unwrap().is_none());
        } else {
            assert!(slot.document(1024).unwrap().is_none());
        }
        assert!(!blob(root.path(), bytes).exists());
    }
}

#[tokio::test]
async fn footprint_reads_totals_without_creating_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("oci-cache");
    assert_eq!(footprint(&path).unwrap(), None);
    assert!(!path.exists());
    let cache = Cache::open(&path, 1024).unwrap();
    let slot = cache
        .slot(&source("team/a"), &digest(b"doc"))
        .await
        .unwrap();
    slot.store(b"doc").await.unwrap();
    let expected = Footprint { bytes: 3, blobs: 1 };
    assert_eq!(footprint(&path).unwrap(), Some(expected));
}
