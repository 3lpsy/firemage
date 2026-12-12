#[test]
fn filenames_cannot_inject_headers_or_paths() {
    let value = super::attachment("../résult\r\n\".bin", "inode-12").unwrap();
    assert_eq!(
        value,
        "attachment; filename=\"inode-12\"; filename*=UTF-8''r%C3%A9sult%0D%0A%22.bin"
    );
    assert_eq!(
        super::attachment("..", "inode-2").unwrap(),
        "attachment; filename=\"inode-2\"; filename*=UTF-8''inode-2"
    );
    assert!(super::attachment(&"a".repeat(1025), "inode-2").is_err());
    assert!(super::attachment("a.txt", "x\"; filename=y").is_err());
}
