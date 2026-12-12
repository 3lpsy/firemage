use super::*;
use std::os::unix::fs::symlink;

#[test]
fn allocation_excludes_nested_roots_and_counts_hardlinks_once_without_following_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("assets");
    std::fs::create_dir(&nested).unwrap();
    let file = nested.join("sparse");
    std::fs::File::create(&file)
        .unwrap()
        .set_len(1024 * 1024 * 1024)
        .unwrap();
    std::fs::write(nested.join("content"), vec![1u8; 8192]).unwrap();
    std::fs::hard_link(nested.join("content"), root.path().join("alias")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("hidden"), vec![2u8; 65536]).unwrap();
    symlink(outside.path(), root.path().join("outside")).unwrap();
    let usage = measure(vec![
        ("Assets".into(), nested.clone()),
        ("Other".into(), root.path().into()),
    ]);
    assert!(usage.directories.iter().all(|row| row.complete));
    let expected: u64 = [
        root.path().to_path_buf(),
        nested.clone(),
        file,
        nested.join("content"),
        root.path().join("outside"),
    ]
    .iter()
    .map(|path| std::fs::symlink_metadata(path).unwrap().blocks() * 512)
    .sum();
    assert_eq!(
        usage
            .directories
            .iter()
            .map(|row| row.allocated_bytes)
            .sum::<u64>(),
        expected
    );
}

#[test]
fn directory_enumeration_stops_at_the_shared_work_limit() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..20 {
        std::fs::write(root.path().join(index.to_string()), [1; 8192]).unwrap();
    }
    let usage = measure_limited(
        vec![("Data".into(), root.path().into())],
        4,
        Instant::now() + Duration::from_secs(60),
    );
    assert!(!usage.directories[0].complete);
    assert_eq!(
        usage.directories[0].allocated_bytes,
        root.path().metadata().unwrap().blocks() * 512
    );
}

#[tokio::test]
async fn cancelled_request_keeps_scan_serialized_and_populates_cache() {
    let cache: Cache = Arc::new(Mutex::new(None));
    let (started, running) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let task = tokio::spawn(cached_usage(cache.clone(), vec![], move |_| {
        started.send(()).unwrap();
        wait.recv().unwrap();
        HostStorage {
            measured_at: 123,
            directories: vec![],
        }
    }));
    running.await.unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(
        cache.try_lock().is_err(),
        "blocking scan must retain the cache lock"
    );
    release.send(()).unwrap();
    let value = tokio::time::timeout(
        Duration::from_secs(5),
        cached_usage(cache, vec![], |_| {
            panic!("completed scan should have filled the cache")
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(value.measured_at, 123);
}
