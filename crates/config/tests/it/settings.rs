use firemage_config::{Config, Server};
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn credential_replacement_is_private_and_does_not_follow_symlinks() {
    let directory = tempfile::tempdir().unwrap();
    let token = directory.path().join("session.toml");
    let other = directory.path().join("unrelated.txt");
    std::fs::write(&other, "keep").unwrap();
    symlink(&other, &token).unwrap();
    firemage_config::write_private(&token, b"first-secret").unwrap();
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
    assert!(
        !std::fs::symlink_metadata(&token)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::metadata(&token).unwrap().permissions().mode() & 0o777,
        0o600
    );
    firemage_config::write_private(&token, b"second-secret").unwrap();
    assert_eq!(std::fs::read(&token).unwrap(), b"second-secret");
    // A planted `<path>.tmp` symlink is never the write's temp file, so it is neither followed
    // nor an obstacle.
    symlink(&other, token.with_extension("tmp")).unwrap();
    firemage_config::write_private(&token, b"third-secret").unwrap();
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
    assert_eq!(std::fs::read(&token).unwrap(), b"third-secret");
}

#[test]
fn private_write_survives_a_stale_temp_file_and_replaces_the_target() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("record");
    std::fs::write(target.with_extension("tmp"), b"crashed mid-write").unwrap();
    std::fs::write(&target, b"old").unwrap();
    firemage_config::write_private(&target, b"exact bytes\n").unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"exact bytes\n");
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // No temp file of our own is left behind; the stale one stays untouched.
    let names: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"record.tmp".to_owned()), "{names:?}");
}

#[test]
fn configuration_rejects_unknown_fields_and_invalid_session_lifetimes() {
    assert!(toml::from_str::<Config>("[server]\nsession_ttl_typo = 600").is_err());
    for ttl in [0, 59, 2_592_001, u64::MAX] {
        assert!(
            Server {
                session_ttl: Some(ttl),
                ..Default::default()
            }
            .session_ttl()
            .is_err()
        );
    }
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing.toml");
    assert!(firemage_config::read(&missing, false).is_ok());
    assert!(firemage_config::read(&missing, true).is_err());
}
