use super::*;
#[test]
fn confines_paths_and_links() {
    for path in [b"/a".as_slice(), b"a/../b", b"a//b", b".", b"a\0b"] {
        assert!(RelativePath::new(path).is_err());
    }
    let path = RelativePath::new(b"dir/link".as_slice()).unwrap();
    assert!(path.ensure_safe_link(b"../file").is_ok());
    assert!(path.ensure_safe_link(b"../../outside").is_err());
    let bytes = RelativePath::new(vec![255, b'/', 254]).unwrap();
    assert_eq!(
        serde_json::from_str::<RelativePath>(&serde_json::to_string(&bytes).unwrap()).unwrap(),
        bytes
    );
}
#[test]
fn display_escapes_terminal_control_bytes() {
    let path = RelativePath::new(b"dir/\x1b[2Jsock".to_vec()).unwrap();
    assert_eq!(path.to_string(), "dir/\\x1b[2Jsock");
}
