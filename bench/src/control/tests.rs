use super::*;
use std::time::Duration;

#[test]
fn owned_roots_are_removed_only_with_their_marker_and_parent() {
    let parent = tempfile::tempdir().unwrap();
    let root = owned_root(parent.path(), "case").unwrap();
    std::fs::write(root.join("data"), "x").unwrap();
    let nested = owned_root(&root, "nested").unwrap();
    assert!(remove_owned(&nested, parent.path()).is_err());
    std::fs::remove_file(root.join(MARKER)).unwrap();
    assert!(
        remove_owned(&root, parent.path())
            .unwrap_err()
            .message
            .contains("marker")
    );
    std::fs::write(root.join(MARKER), "firemage-mount-bench-v1\n").unwrap();
    remove_owned(&root, parent.path()).unwrap();
    assert!(!root.exists());
}

/// Processes whose process group and session are both `group`, as `stop_group` counts them.
fn members(group: i32) -> usize {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| {
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            let fields = stat_fields(&stat)?;
            let pgid = fields.get(2)?.parse::<i32>().ok()?;
            let sid = fields.get(3)?.parse::<i32>().ok()?;
            (pgid == group && sid == group && fields[0] != "Z").then_some(())
        })
        .count()
}

#[test]
fn stopping_a_group_reaps_its_descendants() {
    let mut command = clean("sh");
    command.args(["-c", "sleep 30 & sleep 30"]);
    let mut child = own_session(&mut command).spawn().unwrap();
    let group = child.id() as i32;
    // Process start can be slow while parallel tests hash large corpora.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while members(group) < 2 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        members(group) >= 2,
        "the leader and its background child share one session"
    );
    stop_group(&mut child, Duration::from_secs(5)).unwrap();
    assert_eq!(members(group), 0);
}

#[test]
fn bounded_commands_time_out() {
    assert!(run_bounded(clean("sleep").arg("5"), Duration::from_millis(100)).is_err());
    run_bounded(&mut clean("true"), Duration::from_secs(5)).unwrap();
}
