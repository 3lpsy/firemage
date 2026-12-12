use super::{ensure_socket_path_fits, range::overlaps, socket_path};
use std::path::Path;

#[test]
fn managed_socket_paths_stay_short_and_unique() {
    let dir = Path::new("/home/runner/.cache/act/c3719452c33afdf8/hostexecutor/data");
    let first = socket_path(dir);
    assert_eq!(first.parent().unwrap(), dir.join("sockets"));
    assert_eq!(first.file_name().unwrap().len(), 12 + ".sock".len());
    assert_ne!(first, socket_path(dir));
    assert!(first.as_os_str().len() < 108);
    ensure_socket_path_fits(dir).unwrap();
    let deep = Path::new("/").join("d".repeat(81));
    assert!(ensure_socket_path_fits(&deep).is_err());
    ensure_socket_path_fits(&Path::new("/").join("d".repeat(80))).unwrap();
}

// Every overlapping entry is listed; ranges touching either end of the jailer range do not overlap.
#[test]
fn reserved_range_overlaps_list_every_entry() {
    let files = [
        (
            "/etc/passwd",
            "root:x:0:0::/root:/bin/sh\nalice:x:100005:100005::/home/alice:/bin/sh\n".to_owned(),
        ),
        ("/etc/group", "ops:x:100010:\nwheel:x:10:\n".to_owned()),
        (
            "/etc/subuid",
            "bob:99000:1000\ncarol:100999:10\nerin:101000:5\n".to_owned(),
        ),
        ("/etc/subgid", "\n".to_owned()),
    ];
    assert_eq!(
        overlaps(100000, 1000, &files).unwrap(),
        [
            "/etc/passwd: alice (100005)",
            "/etc/group: ops (100010)",
            "/etc/subuid: carol 100999+10",
        ]
    );
    let malformed = [("/etc/subgid", "dave:1\n".to_owned())];
    let error = overlaps(100000, 1000, &malformed).unwrap_err().to_string();
    assert!(
        error.contains("invalid subordinate identity file"),
        "{error}"
    );
}
