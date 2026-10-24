use super::file::read;

#[test]
fn edits_preserve_named_route_ids_and_validate_input() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("service.toml");
    let input = r#"
alias = "shell"
[listener]
mode = "tcp"
bind = { address = "127.0.0.1", port = 2222 }
[[routes]]
name = "ssh"
guest_port = 22
"#;
    std::fs::write(&path, input).unwrap();
    let original = read(&path, None).unwrap();
    std::fs::write(&path, input.replace("guest_port = 22", "guest_port = 2022")).unwrap();
    let edited = read(&path, Some(&original)).unwrap();
    assert_eq!(original.routes[0].id, edited.routes[0].id);
    assert_eq!(edited.routes[0].guest_port, 2022);
    std::fs::write(&path, input.replace("guest_port = 22", "guest_port = 0")).unwrap();
    assert!(read(&path, Some(&original)).is_err());
}
