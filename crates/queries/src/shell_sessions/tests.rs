use super::*;
use serde_json::json;

fn session(name: &str) -> ShellSessionDefinition {
    ShellSessionDefinition {
        name: name.into(),
        command: vec!["/usr/local/bin/enter".into(), "codex".into()],
        user: Some("agent".into()),
        cwd: Some("/work/api".into()),
    }
}

// A file database, so reopening it stands in for a daemon restart.
async fn fixture(path: &std::path::Path) -> (sea_orm::DatabaseConnection, String, String, String) {
    let db = crate::connect(&format!("sqlite://{}?mode=rwc", path.display()))
        .await
        .unwrap();
    let mut users = Vec::new();
    for name in ["owner", "other"] {
        users.push(
            crate::add_user(&db, name.into(), None, true, None)
                .await
                .unwrap()
                .id,
        );
    }
    let spec = json!({"name":"agent"}).to_string();
    let vm = crate::insert_vm(&db, &users[0], "agent", spec, "/tmp/agent.sock".into())
        .await
        .unwrap()
        .id;
    let other = users.pop().unwrap();
    (db, users.pop().unwrap(), other, vm)
}

#[tokio::test]
async fn added_sessions_persist_by_name_and_stay_with_their_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("firemage.db");
    let (db, owner, other, vm) = fixture(&path).await;
    for name in ["zeta", "codex-api"] {
        insert_shell_session(&db, &owner, &vm, &session(name), 1)
            .await
            .unwrap();
    }
    assert!(
        insert_shell_session(&db, &owner, &vm, &session("zeta"), 2)
            .await
            .is_err()
    );
    let invalid = ShellSessionDefinition {
        command: vec!["codex".into()],
        ..session("relative")
    };
    assert!(
        insert_shell_session(&db, &owner, &vm, &invalid, 2)
            .await
            .is_err()
    );
    drop(db);
    let db = crate::connect(&format!("sqlite://{}?mode=rwc", path.display()))
        .await
        .unwrap();
    let listed = added_shell_sessions(&db, &owner, &vm).await.unwrap();
    assert_eq!(listed, [session("codex-api"), session("zeta")]);
    assert!(
        added_shell_sessions(&db, &other, &vm)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        !delete_shell_session(&db, &other, &vm, "zeta")
            .await
            .unwrap()
    );
    assert!(
        delete_shell_session(&db, &owner, &vm, "zeta")
            .await
            .unwrap()
    );
    assert!(
        !delete_shell_session(&db, &owner, &vm, "zeta")
            .await
            .unwrap()
    );
    crate::delete_vm(&db, &owner, &vm).await.unwrap();
    assert!(
        added_shell_sessions(&db, &owner, &vm)
            .await
            .unwrap()
            .is_empty()
    );
}
