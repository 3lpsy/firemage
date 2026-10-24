use super::dispose::{ensure_safe, is_layout};
use std::path::Path;

#[test]
fn dispose_refuses_system_home_and_working_directories() {
    let home = Some(Path::new("/home/user"));
    let cwd = Path::new("/srv/work");
    for dir in ["/", "/home", "/var", "/home/user", "/srv/work", "/srv"] {
        assert!(ensure_safe(Path::new(dir), home, cwd).is_err(), "{dir}");
    }
    for dir in ["/var/lib/firemage", "/home/user/data", "/srv/work-data"] {
        ensure_safe(Path::new(dir), home, cwd).unwrap();
    }
}

#[test]
fn forced_dispose_still_needs_a_data_directory_layout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.txt"), "keep").unwrap();
    assert!(!is_layout(dir.path()));
    std::fs::write(dir.path().join("firemage.db"), "").unwrap();
    assert!(is_layout(dir.path()));
}
