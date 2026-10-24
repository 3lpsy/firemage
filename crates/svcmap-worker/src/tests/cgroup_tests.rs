use super::*;

#[test]
fn abandoned_cleanup_preserves_live_owners_nonempty_groups_and_unrelated_paths() {
    let directory = tempfile::tempdir().unwrap();
    let pid = std::process::id();
    let start = process_start(pid).unwrap();
    let name = |start| format!("firemage-service-{pid}-{start}-{}", uuid::Uuid::new_v4());
    let live = directory.path().join(name(start));
    let abandoned = directory.path().join(name(start + 1));
    let occupied = directory.path().join(name(start + 1));
    let unrelated = directory.path().join("firemage-service-unrecognized");
    for path in [&live, &abandoned, &occupied, &unrelated] {
        std::fs::create_dir(path).unwrap();
    }
    std::fs::write(occupied.join("retained"), "").unwrap();
    remove_abandoned_groups(directory.path());
    assert!(live.is_dir());
    assert!(!abandoned.exists());
    assert!(occupied.is_dir());
    assert!(unrelated.is_dir());
}
