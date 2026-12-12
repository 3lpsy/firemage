use super::*;
use firemage_wire::ShellSessionConfig;

fn session(name: &str) -> ShellSessionDefinition {
    ShellSessionDefinition {
        name: name.into(),
        command: vec!["/usr/local/bin/enter".into(), "codex".into()],
        user: None,
        cwd: Some("/work/api".into()),
    }
}

fn is_conflict(error: &anyhow::Error) -> bool {
    error.is::<ShellSessionConflict>()
}

// A stopped VM whose terminal allows three named sessions and configures `claude`.
async fn fixture(directory: &std::path::Path) -> (Runtime, String, String, VmSpec) {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.join("data")),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"agent", "security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example:test"},
        "web_terminal":{"command":["/bin/bash","-i"],"max_sessions":3,"sessions":{"claude":{}}}
    }))
    .unwrap();
    let vm = runtime.define(&owner.id, spec.clone()).await.unwrap();
    (runtime, owner.id, vm.id, spec)
}

#[tokio::test]
async fn added_sessions_keep_names_unique_and_within_the_session_limit() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let (runtime, owner, vm, _) = fixture(directory.path()).await;
    runtime
        .add_shell_session(&owner, &vm, &session("codex-api"))
        .await
        .unwrap();
    for taken in ["claude", "codex-api"] {
        let error = runtime
            .add_shell_session(&owner, &vm, &session(taken))
            .await
            .unwrap_err();
        assert!(is_conflict(&error), "{error:#}");
    }
    runtime
        .add_shell_session(&owner, &vm, &session("docs"))
        .await
        .unwrap();
    let full = runtime
        .add_shell_session(&owner, &vm, &session("third"))
        .await
        .unwrap_err();
    assert!(
        is_conflict(&full) && full.to_string().contains("at most 3"),
        "{full:#}"
    );
    let relative = ShellSessionDefinition {
        command: vec!["codex".into()],
        ..session("relative")
    };
    let invalid = runtime
        .add_shell_session(&owner, &vm, &relative)
        .await
        .unwrap_err();
    assert!(!is_conflict(&invalid), "{invalid:#}");
    let names: Vec<_> = runtime.added_shell_sessions(&owner, &vm).await.unwrap();
    assert_eq!(names, [session("codex-api"), session("docs")]);
    // Another owner's VM is not found, whatever the session.
    let stranger = "00000000-0000-4000-8000-000000000009";
    assert!(runtime.added_shell_sessions(stranger, &vm).await.is_err());
    assert!(
        runtime
            .add_shell_session(stranger, &vm, &session("x"))
            .await
            .is_err()
    );
    assert!(
        runtime
            .delete_shell_session(stranger, &vm, "docs")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn only_added_sessions_delete_and_configured_names_cannot_shadow_them() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let (runtime, owner, vm, mut spec) = fixture(directory.path()).await;
    runtime
        .add_shell_session(&owner, &vm, &session("codex-api"))
        .await
        .unwrap();
    let configured = runtime
        .delete_shell_session(&owner, &vm, "claude")
        .await
        .unwrap_err();
    assert!(is_conflict(&configured), "{configured:#}");
    let missing = runtime
        .delete_shell_session(&owner, &vm, "absent")
        .await
        .unwrap_err();
    assert!(missing.is::<firemage_queries::NotFound>(), "{missing:#}");
    // A configuration edit may not define the added name as a configured session.
    let terminal = spec.web_terminal.as_mut().unwrap();
    terminal
        .sessions
        .insert("codex-api".into(), ShellSessionConfig::default());
    let error = runtime.update(&owner, &vm, spec.clone()).await.unwrap_err();
    assert!(error.to_string().contains("vm session delete"), "{error:#}");
    // A stopped VM has no guest session to kill; the row simply goes.
    runtime
        .delete_shell_session(&owner, &vm, "codex-api")
        .await
        .unwrap();
    assert!(
        runtime
            .added_shell_sessions(&owner, &vm)
            .await
            .unwrap()
            .is_empty()
    );
    runtime.update(&owner, &vm, spec).await.unwrap();
    // Without a web terminal nothing can be added.
    let row = firemage_queries::vm(&runtime.db, &owner, &vm)
        .await
        .unwrap();
    let mut disabled: VmSpec = serde_json::from_str(&row.spec).unwrap();
    disabled.web_terminal = None;
    runtime.update(&owner, &vm, disabled).await.unwrap();
    let error = runtime
        .add_shell_session(&owner, &vm, &session("late"))
        .await
        .unwrap_err();
    assert!(is_conflict(&error), "{error:#}");
}

#[tokio::test]
async fn session_changes_reach_the_vms_log() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let (runtime, owner, vm, _) = fixture(directory.path()).await;
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    runtime
        .add_shell_session(&owner, &vm, &session("codex-api"))
        .await
        .unwrap();
    runtime
        .delete_shell_session(&owner, &vm, "codex-api")
        .await
        .unwrap();
    let shell = firemage_vm_log_layer::VmLogSource::Shell;
    assert_eq!(
        recorded.for_vm(&vm),
        vec![
            (shell, "shell session added".into()),
            (shell, "shell session deleted".into())
        ]
    );
}
