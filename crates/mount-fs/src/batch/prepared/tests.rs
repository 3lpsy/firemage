use super::*;
use std::io::{Seek, Write};

#[test]
fn matching_metadata_does_not_prove_prepared_contents() {
    let root = tempfile::tempdir().unwrap();
    let parent = File::open(root.path()).unwrap();
    let mut batch = PreparedBatch::reserve(parent.as_raw_fd(), 1)
        .unwrap()
        .unwrap();
    let prepared = &mut batch.files[0];
    prepared.file.write_all(b"data").unwrap();
    let digest = Sha256::digest(b"data").into();
    prepared.version = Some((sys::stat(prepared.file.as_raw_fd()).unwrap(), digest));
    prepared.ensure_current(&batch.stage, None).unwrap();
    assert_eq!(prepared.file.stream_position().unwrap(), 4);

    prepared.file.write_all_at(b"evil", 0).unwrap();
    // Model a filesystem returning the same metadata for both contents, without timing luck.
    prepared.version.as_mut().unwrap().0 = sys::stat(prepared.file.as_raw_fd()).unwrap();
    let error = prepared.ensure_current(&batch.stage, None).unwrap_err();
    assert!(firemage_mount_sync::is_changed(&error));
    assert_eq!(prepared.file.stream_position().unwrap(), 4);
}
