use super::*;

#[test]
fn parses_container_baseline_offsets_and_escaped_mount_points() {
    let snapshot = Snapshot::parse(b"1 9 0:3 /container/root / rw - overlay overlay rw\n2 1 8:1 / /data\\040disk rw shared:3 - ext4 /dev/vda rw\n".to_vec()).unwrap();
    assert_eq!(snapshot.records[&1].root, b"/container/root");
    assert_eq!(snapshot.records[&2].point, b"/data disk");
    assert_eq!(snapshot.records[&2].device, (8, 1));
}

#[test]
fn rejects_missing_fields_bad_escapes_and_duplicate_ids() {
    for bytes in [
        b"1 0 8:1 / / rw - ext4 dev".as_slice(),
        b"1 0 8:1 / /bad\\111 rw - ext4 dev rw",
        b"1 0 8:1 / / rw - ext4 dev rw\n1 0 8:2 / /data rw - ext4 dev rw",
        b"1 0 8:x / / rw - ext4 dev rw",
    ] {
        assert!(Snapshot::parse(bytes.to_vec()).is_err());
    }
}
