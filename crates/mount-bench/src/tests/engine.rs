use crate::{config::Config, engine::Engine};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

fn fixture() -> (tempfile::TempDir, Config) {
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        root.path().join(".firemage-benchmark"),
        b"firemage-mount-bench-v1\n",
    )
    .unwrap();
    for name in ["source", "guest-0", "state"] {
        std::fs::create_dir(root.path().join(name)).unwrap();
    }
    let config: Config = serde_json::from_value(
        json!({"schema":1,"root":root.path(),"mode":"local","direction":"vm-to-host"}),
    )
    .unwrap();
    config.ensure_valid().unwrap();
    (root, config)
}

#[test]
fn guest_authority_survives_warm_pass_and_coordinator_reopen() {
    let (root, config) = fixture();
    let source = root.path().join("source/file");
    let guest = root.path().join("guest-0/file");
    std::fs::write(&guest, b"guest contents").unwrap();
    let mut engine = Engine::open(config, root.path().join("config.json"), None).unwrap();
    assert_eq!(
        engine.sync("first", 0, 30_000, None, None, None).unwrap()["ok"],
        true
    );
    assert_eq!(std::fs::read(&source).unwrap(), b"guest contents");
    std::fs::write(&source, b"host edit must never enter guest").unwrap();
    assert_eq!(
        engine.sync("warm", 0, 30_000, None, None, None).unwrap()["ok"],
        true
    );
    assert_eq!(std::fs::read(&guest).unwrap(), b"guest contents");
    engine.reopen().unwrap();
    std::fs::write(&guest, b"later guest update").unwrap();
    assert_eq!(
        engine.sync("reopen", 0, 30_000, None, None, None).unwrap()["ok"],
        true
    );
    assert_eq!(std::fs::read(&source).unwrap(), b"later guest update");
}

#[test]
fn disconnected_activity_reader_preserves_sync_result() {
    use std::{
        os::{fd::IntoRawFd, unix::net::UnixDatagram},
        sync::Arc,
    };
    let (root, config) = fixture();
    std::fs::write(root.path().join("guest-0/file"), b"contents").unwrap();
    let (sender, receiver) = UnixDatagram::pair().unwrap();
    let channel = Arc::new(crate::progress::Channel::inherit(sender.into_raw_fd()).unwrap());
    drop(receiver);
    let mut engine = Engine::open(config, root.path().join("config.json"), Some(channel)).unwrap();
    let result = engine
        .sync("disconnected", 0, 30_000, None, None, None)
        .unwrap();
    assert_eq!(result["ok"], true);
    assert!(result["live_activity"]["error"].is_string());
    assert_eq!(
        std::fs::read(root.path().join("source/file")).unwrap(),
        b"contents"
    );
}

#[test]
fn config_rejects_symlink_roots_and_non_private_directories() {
    let (root, config) = fixture();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(config.ensure_valid().is_err());
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir(root.path().join("guest-0")).unwrap();
    std::os::unix::fs::symlink(root.path().join("source"), root.path().join("guest-0")).unwrap();
    assert!(config.ensure_valid().is_err());
}

#[test]
fn timing_configuration_requires_explicit_instrumented_channel() {
    let (_root, mut config) = fixture();
    config.batch_timing = true;
    assert!(config.ensure_valid().is_err());
    config.activity_fd = Some(3);
    assert_eq!(
        config.ensure_valid().is_ok(),
        cfg!(feature = "benchmark-faults")
    );
    config.mode = crate::config::Mode::Worker;
    assert!(config.ensure_valid().is_err());
}

#[test]
fn background_start_is_explicit_and_unavailable_to_direct_sessions() {
    let (_root, config) = fixture();
    let request = crate::command::Request::parse(
        br#"{"id":"background","command":"background_start","attachment":0}"#,
    )
    .unwrap();
    let mut session =
        crate::session::Session::open(config.clone(), config.root.join("session.json")).unwrap();
    assert!(session.execute(&request.id, request.command).is_err());
    assert!(
        crate::command::Request::parse(
            br#"{"id":"bad","command":"background_start","timeout_ms":0}"#
        )
        .is_err()
    );
    assert!(crate::command::duration(0).is_err());
    assert_eq!(
        crate::command::duration(300_000).unwrap(),
        std::time::Duration::from_secs(300)
    );
}
