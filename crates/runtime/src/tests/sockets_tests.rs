use super::{ensure_socket_path_fits, socket_path};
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
