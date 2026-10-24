use super::*;

fn old_views(directory: &std::path::Path) -> Views {
    let backing = directory.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&backing).unwrap();
    std::fs::write(directory.join("views.json"), b"old proof").unwrap();
    serde_json::from_value(serde_json::json!({
        "boot":"earlier-boot", "roots":{"mount":{
            "destination":"/must-not-be-opened", "backing":backing,
            "device":u64::MAX, "inode":u64::MAX, "original_mount":u64::MAX,
            "backing_mount":u64::MAX - 1, "destination_mount":u64::MAX - 2
        }}
    }))
    .unwrap()
}

#[test]
fn stale_boot_retirement_removes_only_empty_generated_backings_without_mount_ids() {
    let directory = tempfile::tempdir().unwrap();
    let views = old_views(directory.path());
    let unrelated = directory.path().join("unrelated");
    std::fs::write(&unrelated, b"keep").unwrap();
    retire_in(&views, directory.path()).unwrap();
    assert!(!directory.path().join("views.json").exists());
    assert!(!std::path::Path::new(&views.roots["mount"].backing).exists());
    assert_eq!(std::fs::read(unrelated).unwrap(), b"keep");
}

#[test]
fn stale_boot_retirement_keeps_nonempty_data_and_rejects_unproven_paths() {
    let directory = tempfile::tempdir().unwrap();
    let mut views = old_views(directory.path());
    let content = std::path::Path::new(&views.roots["mount"].backing).join("keep");
    std::fs::write(&content, b"keep").unwrap();
    assert!(retire_in(&views, directory.path()).is_err());
    assert_eq!(std::fs::read(content).unwrap(), b"keep");
    views.roots.get_mut("mount").unwrap().backing =
        directory.path().join("unproven").to_str().unwrap().into();
    std::fs::create_dir(&views.roots["mount"].backing).unwrap();
    assert!(retire_in(&views, directory.path()).is_err());
    assert!(std::path::Path::new(&views.roots["mount"].backing).exists());
    assert!(directory.path().join("views.json").is_file());
}
