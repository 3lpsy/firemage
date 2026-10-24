#[test]
fn source_identity_follows_the_directory_inode() {
    let state = tempfile::tempdir().unwrap();
    let first = super::source_identity::ensure(state.path(), (1, 2)).unwrap();
    assert_eq!(
        super::source_identity::ensure(state.path(), (1, 2)).unwrap(),
        first
    );
    let fresh_state = tempfile::tempdir().unwrap();
    assert_ne!(
        super::source_identity::ensure(fresh_state.path(), (1, 2)).unwrap(),
        first
    );
    assert_ne!(
        super::source_identity::ensure(state.path(), (1, 3)).unwrap(),
        first
    );
}
