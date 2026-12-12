use super::generator::{BLOCK, STAMP_NS};
use super::*;
use std::os::unix::fs::MetadataExt;

#[test]
fn blocks_are_the_versioned_shake256_stream() {
    let first = block(0, 0);
    assert_eq!(first.len(), BLOCK);
    // Pins generator v1 against an independent SHAKE256 (OpenSSL) over seed and packed indices.
    assert_eq!(
        hex::encode(&first[..16]),
        "11148462f82d7561ed5934d701c302ee"
    );
    assert_eq!(
        hex::encode(&block(7, 1)[..16]),
        "76458307e7df9fb0213ae58f972a612e"
    );
    assert_ne!(block(0, 1), first);
    assert_ne!(block(1, 0), first);
}

#[test]
fn files_are_stamped_and_hash_what_was_written() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("a/b/file");
    let sha = write_file(&path, BLOCK as u64 + 10, 7, false).unwrap();
    assert_eq!(sha, crate::jsonio::digest(&path).unwrap());
    let metadata = std::fs::metadata(&path).unwrap();
    assert_eq!(metadata.len(), BLOCK as u64 + 10);
    assert_eq!(metadata.mode() & 0o777, 0o644);
    assert_eq!(
        metadata.mtime() * 1_000_000_000 + metadata.mtime_nsec(),
        STAMP_NS
    );
    let duplicate = write_file(&directory.path().join("dup"), 100, 99, true).unwrap();
    assert_eq!(
        duplicate,
        write_file(&directory.path().join("zero"), 100, 0, false).unwrap()
    );
}

#[test]
fn trees_use_whole_second_stamps_when_asked() {
    let directory = tempfile::tempdir().unwrap();
    tree(directory.path(), 300, 16, false, true, false).unwrap();
    let file = std::fs::metadata(directory.path().join("d0001/f000299")).unwrap();
    assert_eq!(file.mtime_nsec(), 0);
    assert_eq!(
        std::fs::metadata(directory.path().join("d0001"))
            .unwrap()
            .mtime_nsec(),
        0
    );
}
