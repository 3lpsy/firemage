#![allow(unsafe_code)]
use crate::Runtime;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

// A delete whose files fail to go drops the row but keeps the jail UID reserved for them.
#[tokio::test]
async fn failed_delete_keeps_the_jail_identity_reserved() {
    if unsafe { libc::geteuid() } == 0 {
        return; // root ignores the permission that makes removal fail here
    }
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(json!({"name":"vm"})).unwrap(),
        )
        .await
        .unwrap();
    let identity = directory.path().join("jailer-identities").join(&vm.id);
    std::fs::create_dir_all(identity.parent().unwrap()).unwrap();
    std::fs::write(&identity, "2000000000\n").unwrap();
    let locked = runtime.directory(&vm.id).join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("disk"), b"x").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let result = runtime.delete(&user.id, &vm.id).await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    let error = result.unwrap_err().to_string();
    assert!(error.contains("files remain"), "{error}");
    assert!(
        identity.exists(),
        "identity released while its files remain"
    );
    assert!(
        firemage_queries::vm(&runtime.db, &user.id, &vm.id)
            .await
            .is_err()
    );
}
