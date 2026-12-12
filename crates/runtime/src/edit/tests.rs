use crate::Runtime;
use firemage_wire::{EnvironmentValue, VmAction, VmSpec, VmState};
use serde_json::json;

mod catalog;
mod vm_log;

#[tokio::test]
async fn stop_preempts_an_edit_before_normalization_and_survives_client_disconnect() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "stop-editor".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"before-stop"})).unwrap(),
        )
        .await
        .unwrap();
    let assets = runtime.lock("file-assets").await;
    let mut candidate = vm.spec.clone();
    candidate.name = "must-not-commit".into();
    let update = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), vm.id.clone());
        async move { runtime.update(&owner, &id, candidate).await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while runtime.try_lock(&vm.id).await.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let stop_request = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), vm.id.clone());
        async move { runtime.action(&owner, &id, VmAction::Stop).await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !runtime.stop_admissions.lock().unwrap().contains_key(&vm.id) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    stop_request.abort();
    drop(assets);
    let error = tokio::time::timeout(std::time::Duration::from_secs(10), update)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("Stop"), "{error:#}");
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
                .await
                .unwrap();
            assert_eq!(row.name, "before-stop");
            if row.state == "stopped"
                && !runtime.stop_admissions.lock().unwrap().contains_key(&vm.id)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(runtime.live_updates.lock().unwrap().is_empty());
    let (first, _) = runtime.begin_stop(&vm.id).unwrap();
    let (second, _) = runtime.begin_stop(&vm.id).unwrap();
    drop(first);
    assert!(runtime.begin_live_update(&vm.id).is_err());
    drop(second);
    assert!(runtime.begin_live_update(&vm.id).is_ok());
}

#[tokio::test]
async fn terminal_vm_edits_keep_stopped_provenance_with_a_stale_socket() {
    for state in ["stopped", "failed"] {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
            .await
            .unwrap();
        let runtime = Runtime::new(
            db.clone(),
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                ..Default::default()
            },
        );
        let spec: VmSpec = serde_json::from_value(json!({
            "name":"environment-edit", "environment":{"REGION":"before"}
        }))
        .unwrap();
        let vm = runtime.define(&user.id, spec.clone()).await.unwrap();
        let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
        std::fs::create_dir_all(std::path::Path::new(&row.socket).parent().unwrap()).unwrap();
        firemage_test_support::stale_unix_socket(std::path::Path::new(&row.socket)).unwrap();
        assert!(std::path::Path::new(&row.socket).exists());
        firemage_queries::set_vm_state(&db, row, state, Some("previous failure".into()), None)
            .await
            .unwrap();
        let mut updated_spec = spec.clone();
        updated_spec
            .environment
            .insert("REGION".into(), EnvironmentValue::Plain("after".into()));
        let updated = runtime
            .update(&user.id, &vm.id, updated_spec)
            .await
            .unwrap();
        assert_eq!(updated.state, VmState::Stopped);
        assert!(updated.error.is_none());
        for _ in 0..2 {
            assert_eq!(
                runtime
                    .action(&user.id, &vm.id, VmAction::Refresh)
                    .await
                    .unwrap()
                    .state,
                VmState::Stopped
            );
        }
        let mut second_edit = updated.spec;
        second_edit.memory_mib += 64;
        let updated = runtime.update(&user.id, &vm.id, second_edit).await.unwrap();
        assert_eq!(updated.state, VmState::Stopped);
        let saved = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
        assert!(saved.pid.is_none() && saved.process_start.is_none());
        let saved: VmSpec = serde_json::from_str(&saved.spec).unwrap();
        // Preparation regenerates its seed from the saved definition on each stopped start.
        let files = runtime.seed_files(&user.id, &saved).await.unwrap();
        let script = files
            .iter()
            .find(|file| file.path == "firemage/environment.sh")
            .unwrap();
        let output = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!("{}\nprintf '%s' \"$REGION\"", script.content),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"after");
    }
}

#[tokio::test]
async fn mount_assignment_merges_current_config_and_rejects_stale_mount_state() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "mount-editor".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let spec: VmSpec =
        serde_json::from_value(json!({"name":"mount-edit","memory_mib":128})).unwrap();
    let vm = runtime.define(&owner.id, spec.clone()).await.unwrap();
    let initial: firemage_wire::MountAttachments = serde_json::from_value(json!({
        "mounts":[],"managed_init":true,"expected":{"mounts":[],"mount_init":null}
    }))
    .unwrap();
    let mut concurrent = spec;
    concurrent.memory_mib = 512;
    runtime.update(&owner.id, &vm.id, concurrent).await.unwrap();
    let saved = runtime
        .assign_mounts(&owner.id, &vm.id, initial.clone())
        .await
        .unwrap();
    assert_eq!(saved.spec.memory_mib, 512);
    assert_eq!(
        saved.spec.mount_init,
        Some(firemage_wire::MountInit::ManagedV1)
    );
    assert!(
        runtime
            .assign_mounts(&owner.id, &vm.id, initial)
            .await
            .unwrap_err()
            .to_string()
            .contains("VM mounts changed")
    );
    let legacy = serde_json::from_value(json!({"mounts":[]})).unwrap();
    assert_eq!(
        runtime
            .assign_mounts(&owner.id, &vm.id, legacy)
            .await
            .unwrap()
            .spec
            .mount_init,
        Some(firemage_wire::MountInit::ManagedV1)
    );
}

#[tokio::test]
async fn editor_revision_stays_bound_to_its_spec_across_status_reads() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "editor".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let loaded = runtime
        .define(
            &owner.id,
            serde_json::from_value(json!({"name":"before"})).unwrap(),
        )
        .await
        .unwrap();
    let mut changed = loaded.spec.clone();
    changed.name = "concurrent".into();
    let current = runtime
        .update_if_match(&owner.id, &loaded.id, changed, Some(&loaded.spec_revision))
        .await
        .unwrap();
    let status = runtime.update_status(&owner.id, &loaded.id).await.unwrap();
    assert_eq!(status.spec_revision, current.spec_revision);
    assert_ne!(loaded.spec_revision, status.spec_revision);
    let error = runtime
        .update_if_match(
            &owner.id,
            &loaded.id,
            loaded.spec,
            Some(&loaded.spec_revision),
        )
        .await
        .unwrap_err();
    assert!(error.is::<crate::VmRevisionConflict>());
    assert_eq!(
        firemage_queries::vm(&runtime.db, &owner.id, &loaded.id)
            .await
            .unwrap()
            .name,
        "concurrent"
    );
}

#[test]
fn classifier_reports_every_restart_field_before_live_application() {
    let before: VmSpec = serde_json::from_value(json!({"name":"vm", "web_terminal":{}})).unwrap();
    let mut after = before.clone();
    after.name = "new-name".into();
    after
        .environment
        .insert("TOKEN".into(), EnvironmentValue::Plain("new".into()));
    after.memory_mib = 512;
    after.web_terminal.as_mut().unwrap().scrollback_kib = 512;
    let fields = firemage_wire::vm_changed_fields(&before, &after).unwrap();
    assert_eq!(
        fields
            .iter()
            .filter(|f| f.requires_restart)
            .map(|f| f.field.as_str())
            .collect::<Vec<_>>(),
        vec!["environment", "memory_mib", "web_terminal.scrollback_kib"]
    );
    assert!(
        fields
            .iter()
            .any(|f| f.field == "name" && !f.requires_restart)
    );
}

async fn live_fixture() -> (
    tempfile::TempDir,
    Runtime,
    String,
    firemage_orm::vms::Model,
    tokio::task::JoinHandle<()>,
) {
    live_fixture_with_state("Running").await
}

#[tokio::test]
async fn running_rootfs_auth_rotation_changes_only_the_saved_pull_identity() {
    let (_dir, runtime, owner, row, server) = live_fixture().await;
    let registry =
        |name: &str| json!({"auth":{"kind":"basic","username":name,"password_secret":"pull-key"}});
    let before: VmSpec = serde_json::from_value(json!({
        "name":"live", "kind":"persistent", "security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","image":"example.test/agent:1","size_mib":32,
                  "connection":{"route":{"mode":"direct"}},"registry":registry("original")}
    }))
    .unwrap();
    firemage_queries::update_vm_spec_live(
        &runtime.db,
        row.clone(),
        before.name.clone(),
        serde_json::to_string(&before).unwrap(),
    )
    .await
    .unwrap();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "pull-key", "fixture")
        .await
        .unwrap();
    let directory = runtime.directory(&row.id);
    std::fs::create_dir_all(&directory).unwrap();
    let disk = directory.join("rootfs.ext4");
    std::fs::write(&disk, b"existing").unwrap();
    let mut candidate = before.clone();
    let Some(firemage_wire::Asset::Oci { registry: auth, .. }) = &mut candidate.rootfs else {
        unreachable!()
    };
    *auth = Some(serde_json::from_value(registry("readonly")).unwrap());
    let result = runtime
        .converge(&owner, &row.id, candidate.clone())
        .await
        .unwrap();
    assert!(result.live);
    assert_eq!(result.fields, ["rootfs.registry.auth"]);
    let mut changed = before.clone();
    let Some(firemage_wire::Asset::Oci { image, .. }) = &mut changed.rootfs else {
        unreachable!()
    };
    *image = "example.test/agent:2".into();
    assert!(runtime.converge(&owner, &row.id, changed).await.is_err());
    let stored = firemage_queries::vm(&runtime.db, &owner, &row.id)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<VmSpec>(&stored.spec).unwrap().rootfs,
        candidate.rootfs
    );
    assert_eq!(stored.pid, row.pid);
    assert_eq!(stored.state, "running");
    assert_eq!(std::fs::read(disk).unwrap(), b"existing");
    server.abort();
}

async fn live_fixture_with_state(
    state: &str,
) -> (
    tempfile::TempDir,
    Runtime,
    String,
    firemage_orm::vms::Model,
    tokio::task::JoinHandle<()>,
) {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("api.sock");
    let config = directory.path().join("vmm.json");
    std::fs::write(&config, "{\"network-interfaces\":[]}").unwrap();
    let child = crate::vmm_fixture::spawn_with_state(&socket, &config, state).await;
    let pid = child.id().unwrap() as i32;
    let server = tokio::spawn(async move {
        let _child = child;
        std::future::pending::<()>().await;
    });
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "live-editor".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let mut runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    runtime.routing_admission_fixture = true;
    let row = firemage_queries::insert_vm(
        &runtime.db,
        &owner,
        "live",
        json!({"name":"live", "security":{"mode":"trusted"}}).to_string(),
        socket.to_str().unwrap().into(),
    )
    .await
    .unwrap();
    firemage_queries::set_process(
        &runtime.db,
        &row.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner, &row.id)
        .await
        .unwrap();
    let row = firemage_queries::set_vm_state(
        &runtime.db,
        row,
        &state.to_ascii_lowercase(),
        None,
        Some(pid),
    )
    .await
    .unwrap();
    (directory, runtime, owner, row, server)
}

#[tokio::test]
async fn mixed_live_and_boot_edit_is_atomic_and_live_name_keeps_running() {
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let mut candidate = before.clone();
    candidate.name = "after".into();
    candidate
        .environment
        .insert("KEY".into(), EnvironmentValue::Plain("value".into()));
    let error = runtime
        .update(&owner, &row.id, candidate)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("Requires restart: environment"),
        "{error:#}"
    );
    assert_eq!(
        firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap()
            .spec,
        row.spec
    );
    assert!(runtime.update_journal(&row.id).unwrap().is_none());
    let mut candidate = before;
    candidate.name = "after".into();
    let saved = runtime.update(&owner, &row.id, candidate).await.unwrap();
    assert_eq!(saved.state, VmState::Running);
    assert_eq!(saved.spec.name, "after");
    assert!(runtime.update_journal(&row.id).unwrap().is_none());
    server.abort();
}

#[tokio::test]
async fn legacy_attachment_id_migration_allows_running_and_paused_rename() {
    for (state, expected) in [("Running", VmState::Running), ("Paused", VmState::Paused)] {
        let (directory, mut runtime, owner, row, server) = live_fixture_with_state(state).await;
        runtime.config.asset_dir = Some(directory.path().join("assets"));
        let asset = runtime
            .assets()
            .upload_file_asset(
                &owner,
                firemage_wire::FileAssetUpload {
                    alias: "legacy".into(),
                    filename: "config.txt".into(),
                },
                b"configuration".to_vec(),
            )
            .await
            .unwrap();
        let mut legacy: serde_json::Value = serde_json::from_str(&row.spec).unwrap();
        legacy["attachments"] = json!([{
            "asset_id": asset.id,
            "destination": "/workspace/config.txt"
        }]);
        let row = firemage_queries::update_vm_spec_live(
            &runtime.db,
            row,
            "live".into(),
            legacy.to_string(),
        )
        .await
        .unwrap();
        let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
        assert!(before.attachments[0].attachment_id.is_none());

        let foreign_id = uuid::Uuid::new_v4().to_string();
        let mut foreign = before.clone();
        foreign.name = "foreign".into();
        foreign.attachments[0].attachment_id = Some(foreign_id.clone());
        let error = runtime.update(&owner, &row.id, foreign).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("attachment_id is not part of this VM"),
            "{state}: {error:#}"
        );
        let mut changed_policy = before.clone();
        changed_policy.name = "policy-change".into();
        changed_policy.attachments[0].install = firemage_wire::AssetInstallPolicy::Once;
        let error = runtime
            .update(&owner, &row.id, changed_policy)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("Requires restart: attachments"),
            "{state}: {error:#}"
        );
        let unchanged = firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap();
        assert_eq!(unchanged.spec, row.spec);
        assert_eq!(unchanged.state, state.to_ascii_lowercase());

        let mut renamed = before.clone();
        renamed.name = "renamed".into();
        let saved = runtime.update(&owner, &row.id, renamed).await.unwrap();
        assert_eq!(saved.state, expected);
        assert_eq!(saved.spec.name, "renamed");
        let attachment_id = saved.spec.attachments[0].attachment_id.as_ref().unwrap();
        assert_eq!(
            uuid::Uuid::parse_str(attachment_id)
                .unwrap()
                .get_version_num(),
            4
        );
        assert_ne!(attachment_id, &foreign_id);
        let mut unchanged_binding = saved.spec.attachments[0].clone();
        unchanged_binding.attachment_id = None;
        assert_eq!(
            serde_json::to_value(unchanged_binding).unwrap(),
            serde_json::to_value(&before.attachments[0]).unwrap()
        );
        let persisted = firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap();
        assert_eq!(persisted.name, "renamed");
        assert_eq!(persisted.state, state.to_ascii_lowercase());
        assert_eq!(
            serde_json::from_str::<VmSpec>(&persisted.spec)
                .unwrap()
                .attachments[0]
                .attachment_id
                .as_ref(),
            Some(attachment_id)
        );
        assert!(runtime.update_journal(&row.id).unwrap().is_none());
        server.abort();
    }
}

#[tokio::test]
async fn keep_latest_and_description_are_live_on_a_running_job_without_a_network() {
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let keep_latest = |status: firemage_wire::VmUpdateStatus| {
        let field = status.fields.into_iter().find(|f| f.field == "keep_latest");
        field.map(|f| f.mode)
    };
    let status = runtime.update_status(&owner, &row.id).await.unwrap();
    assert_eq!(keep_latest(status), None, "Persistent VMs keep every run");
    let job = json!({"name":"live", "kind":"job", "security":{"mode":"trusted"}}).to_string();
    let row = firemage_queries::update_vm_spec_live(&runtime.db, row, "live".into(), job)
        .await
        .unwrap();
    let status = runtime.update_status(&owner, &row.id).await.unwrap();
    assert_eq!(keep_latest(status), Some(firemage_wire::VmUpdateMode::Live));
    let mut candidate: VmSpec = serde_json::from_str(&row.spec).unwrap();
    candidate.keep_latest = Some(3);
    candidate.description = Some("Release builds".into());
    let saved = runtime.update(&owner, &row.id, candidate).await.unwrap();
    assert_eq!(
        (saved.state, saved.spec.keep_latest),
        (VmState::Running, Some(3))
    );
    assert_eq!(saved.spec.description.as_deref(), Some("Release builds"));
    server.abort();
}

#[tokio::test]
async fn journal_commit_witness_recovers_current_spec_without_restoring_old_values() {
    for committed in [false, true] {
        let (_directory, runtime, owner, row, server) = live_fixture().await;
        let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
        let mut after = before.clone();
        after.name = "committed".into();
        let journal = runtime
            .new_update_journal(&row, &before, &after, vec!["name".into()])
            .await
            .unwrap();
        runtime.save_update_journal(&journal).unwrap();
        if committed {
            firemage_queries::update_vm_spec_live(
                &runtime.db,
                row.clone(),
                after.name.clone(),
                serde_json::to_string(&after).unwrap(),
            )
            .await
            .unwrap();
        }
        let current = firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap();
        runtime.recover_live_update(&current).await.unwrap();
        let current = firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap();
        assert_eq!(current.name, if committed { "committed" } else { "live" });
        assert!(runtime.update_journal(&row.id).unwrap().is_none());
        server.abort();
    }
}

#[tokio::test]
async fn next_boot_startup_edit_keeps_current_mount_stream_and_generation() {
    let (_directory, runtime, _owner, row, server) = live_fixture().await;
    let mut before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let attachment = serde_json::from_value(json!({
        "mount_id": uuid::Uuid::new_v4().to_string(), "guest_path": "/workspace"
    }))
    .unwrap();
    before.mounts = vec![attachment];
    let mut after = before.clone();
    after.mounts[0].startup = firemage_mount_types::MountStartup::Blocking;
    let journal = runtime
        .new_update_journal(&row, &before, &after, vec!["mounts.startup".into()])
        .await
        .unwrap();
    assert!(journal.generations.is_empty());
    runtime
        .mount_streams
        .lock()
        .await
        .insert(row.id.clone(), vec![before.mounts[0].mount_id.clone()]);
    runtime
        .revoke_live_resources(&row, &after, &journal)
        .await
        .unwrap();
    assert_eq!(
        runtime.mount_streams.lock().await[&row.id],
        vec![before.mounts[0].mount_id.clone()]
    );
    after.mounts[0].guest_path = "/replacement".into();
    let changed = runtime
        .new_update_journal(&row, &before, &after, vec!["mounts".into()])
        .await
        .unwrap();
    assert_eq!(changed.generations.len(), 1);
    server.abort();
}

#[tokio::test]
async fn unexpected_spec_change_is_visible_and_new_process_never_receives_old_operation() {
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let mut after = before.clone();
    after.name = "pending".into();
    let journal = runtime
        .new_update_journal(&row, &before, &after, vec!["name".into()])
        .await
        .unwrap();
    runtime.save_update_journal(&journal).unwrap();
    after.name = "outside".into();
    let current = firemage_queries::update_vm_spec_live(
        &runtime.db,
        row.clone(),
        after.name.clone(),
        serde_json::to_string(&after).unwrap(),
    )
    .await
    .unwrap();
    assert!(
        runtime
            .recover_live_update(&current)
            .await
            .unwrap_err()
            .to_string()
            .contains("outside the pending update")
    );
    assert_eq!(
        firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap()
            .name,
        "outside"
    );
    assert!(
        runtime
            .update_journal(&row.id)
            .unwrap()
            .unwrap()
            .error
            .is_some()
    );
    let mut replacement = current;
    replacement.process_start = Some("different-generation".into());
    runtime.recover_live_update(&replacement).await.unwrap();
    assert!(runtime.update_journal(&row.id).unwrap().is_none());
    server.abort();
}

#[tokio::test]
async fn revocation_intent_recovers_each_durable_phase_and_supersedes_mount_journal() {
    for phase in 0..3 {
        let (_directory, runtime, owner, _row, server) = live_fixture().await;
        let other = firemage_queries::add_user(&runtime.db, "grantee".into(), None, false, None)
            .await
            .unwrap()
            .id;
        let definition = serde_json::from_value(
            json!({"name":"shared", "source":{"kind":"remote","endpoint_id":"workstation"}}),
        )
        .unwrap();
        let mount = firemage_queries::insert_mount(&runtime.db, &owner, &definition, "remote:test")
            .await
            .unwrap();
        firemage_queries::set_mount_grant(
            &runtime.db,
            &owner,
            &mount.id,
            &firemage_wire::MountGrant {
                user_id: other.clone(),
                write: true,
            },
        )
        .await
        .unwrap();
        let spec: VmSpec = serde_json::from_value(
            json!({"name":"mounted", "mounts":[{"mount_id":mount.id,"guest_path":"/work"}]}),
        )
        .unwrap();
        let mut row = firemage_queries::insert_vm(
            &runtime.db,
            &other,
            "mounted",
            serde_json::to_string(&spec).unwrap(),
            "/unused.sock".into(),
        )
        .await
        .unwrap();
        let child = tokio::process::Command::new("sleep")
            .arg("120")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        row.pid = Some(child.id().unwrap() as i32);
        row.process_start = Some(firemage_runtime_process::identity(row.pid.unwrap()).unwrap());
        let mut candidate = spec.clone();
        candidate.mounts[0].guest_path = "/changed".into();
        let mut journal = runtime
            .new_update_journal(&row, &spec, &candidate, vec!["mounts".into()])
            .await
            .unwrap();
        journal.error = Some("injected synchronization failure".into());
        runtime.save_update_journal(&journal).unwrap();
        let path = runtime
            .config
            .data_dir()
            .join("mount-revocations")
            .join(format!("{}-{other}.json", mount.id));
        let intent = json!({"version":1,"owner":owner,"mount":mount.id,"user":other,"write":null,"vms":[row.id]});
        super::journal::durable_write(&path, &serde_json::to_vec(&intent).unwrap()).unwrap();
        assert!(
            runtime
                .ensure_mount_access_current(&other, &mount.id)
                .is_err()
        );
        if phase > 0 {
            firemage_queries::revoke_mount_grant(&runtime.db, &owner, &mount.id, &other)
                .await
                .unwrap();
        }
        if phase > 1 {
            let current = firemage_queries::vm(&runtime.db, &other, &row.id)
                .await
                .unwrap();
            journal.after =
                firemage_wire::vm_spec_revision(&serde_json::from_str(&current.spec).unwrap())
                    .unwrap();
            journal.before.clear();
            runtime.save_update_journal(&journal).unwrap();
        }
        runtime.recover_mount_revocations().await.unwrap();
        assert!(!path.exists());
        let current = firemage_queries::vm(&runtime.db, &other, &row.id)
            .await
            .unwrap();
        let current: VmSpec = serde_json::from_str(&current.spec).unwrap();
        assert!(current.mounts.is_empty());
        assert!(
            firemage_queries::mount_for_use(&runtime.db, &other, &mount.id, false)
                .await
                .is_err()
        );
        let recovered = runtime.update_journal(&row.id).unwrap().unwrap();
        assert_eq!(
            recovered.after,
            firemage_wire::vm_spec_revision(&current).unwrap()
        );
        assert!(!recovered.generations.contains_key(&mount.id));
        assert!(recovered.previous_mounts.is_empty());
        server.abort();
    }
}

#[tokio::test]
async fn committed_mixed_update_revokes_shell_before_mount_validation_can_fail() {
    use tokio::io::AsyncReadExt;
    let (_directory, runtime, _owner, row, server) = live_fixture().await;
    let mut before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    before.web_terminal = Some(Default::default());
    let mut after = before.clone();
    after.web_terminal = None;
    after.mounts = serde_json::from_value(
        json!([{"mount_id":uuid::Uuid::new_v4().to_string(), "guest_path":"/new"}]),
    )
    .unwrap();
    let mut journal = runtime
        .new_update_journal(
            &row,
            &before,
            &after,
            vec!["mounts".into(), "web_terminal".into()],
        )
        .await
        .unwrap();
    let (stream, mut peer) = tokio::net::UnixStream::pair().unwrap();
    let _shell = runtime.track_shell_connection(&row.id, stream).unwrap();
    let result = runtime
        .reconcile_live_edit(&row, &after, &mut journal)
        .await;
    assert!(result.is_err());
    let mut byte = [0; 1];
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(1), peer.read(&mut byte))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    server.abort();
}

#[tokio::test]
async fn terminal_default_command_is_host_only_for_paused_legacy_guests() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let mut before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    before.web_terminal = Some(Default::default());
    let row = firemage_queries::update_vm_spec_live(
        &runtime.db,
        row,
        before.name.clone(),
        serde_json::to_string(&before).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::set_vm_state(&runtime.db, row.clone(), "paused", None, row.pid)
        .await
        .unwrap();
    let status = runtime.update_status(&owner, &row.id).await.unwrap();
    // The server resolves commands, users and sessions on every connection.
    for host_only in [
        "web_terminal.command",
        "web_terminal.user",
        "web_terminal.sessions",
    ] {
        let field = status.fields.iter().find(|field| field.field == host_only);
        assert_eq!(
            field.unwrap().mode,
            firemage_wire::VmUpdateMode::Live,
            "{host_only}"
        );
    }
    assert_eq!(
        status
            .fields
            .iter()
            .find(|field| field.field == "web_terminal")
            .unwrap()
            .mode,
        firemage_wire::VmUpdateMode::Unavailable
    );
    let mut after = before.clone();
    after.web_terminal.as_mut().unwrap().command = vec!["/bin/bash".into()];
    let mut journal = runtime
        .new_update_journal(&row, &before, &after, vec!["web_terminal.command".into()])
        .await
        .unwrap();
    let (stream, mut peer) = tokio::net::UnixStream::pair().unwrap();
    let mut shell = runtime.track_shell_connection(&row.id, stream).unwrap();
    runtime
        .reconcile_live_edit(&row, &after, &mut journal)
        .await
        .unwrap();
    shell.write_all(b"x").await.unwrap();
    let mut byte = [0; 1];
    peer.read_exact(&mut byte).await.unwrap();
    assert_eq!(byte, *b"x");
    server.abort();
}

#[tokio::test]
async fn startup_service_recovery_retains_journal_when_listener_cannot_activate() {
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let route = uuid::Uuid::new_v4().to_string();
    let input = serde_json::from_value(json!({"definition":{
        "alias":"unavailable", "enabled":true, "listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":31099}},
        "routes":[{"id":route,"name":"route","guest_port":80}]
    }, "bindings":[]})).unwrap();
    let map = firemage_queries::insert_service_map(&runtime.db, &owner, &input)
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let mut journal = runtime
        .new_update_journal(&row, &spec, &spec, vec!["services".into()])
        .await
        .unwrap();
    journal.before.clear();
    journal
        .previous_services
        .push(firemage_wire::ServiceAttachment {
            service_map_id: map.id,
            route_id: route,
        });
    runtime.save_update_journal(&journal).unwrap();
    assert!(
        !runtime
            .services
            .enabled
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert!(runtime.recover_live_update(&row).await.is_err());
    assert!(
        runtime
            .update_journal(&row.id)
            .unwrap()
            .unwrap()
            .error
            .is_some()
    );
    server.abort();
}

#[tokio::test]
async fn ordinary_mount_revocation_records_guest_cleanup_after_database_commit() {
    for committed in [false, true] {
        let (_directory, runtime, owner, _row, server) = live_fixture().await;
        let other =
            firemage_queries::add_user(&runtime.db, "revoke-grantee".into(), None, false, None)
                .await
                .unwrap()
                .id;
        let definition = serde_json::from_value(
            json!({"name":"shared", "source":{"kind":"remote","endpoint_id":"workstation"}}),
        )
        .unwrap();
        let mount = firemage_queries::insert_mount(&runtime.db, &owner, &definition, "remote:test")
            .await
            .unwrap();
        firemage_queries::set_mount_grant(
            &runtime.db,
            &owner,
            &mount.id,
            &firemage_wire::MountGrant {
                user_id: other.clone(),
                write: true,
            },
        )
        .await
        .unwrap();
        let spec: VmSpec = serde_json::from_value(
            json!({"name":"mounted", "mounts":[{"mount_id":mount.id,"guest_path":"/work"}]}),
        )
        .unwrap();
        let row = firemage_queries::insert_vm(
            &runtime.db,
            &other,
            "mounted",
            serde_json::to_string(&spec).unwrap(),
            "/unused.sock".into(),
        )
        .await
        .unwrap();
        let child = tokio::process::Command::new("sleep")
            .arg("120")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap() as i32;
        firemage_queries::set_process(
            &runtime.db,
            &row.id,
            pid,
            firemage_runtime_process::identity(pid).unwrap(),
        )
        .await
        .unwrap();
        let row = firemage_queries::vm(&runtime.db, &other, &row.id)
            .await
            .unwrap();
        firemage_queries::set_vm_state(&runtime.db, row.clone(), "running", None, Some(pid))
            .await
            .unwrap();
        let path = runtime
            .config
            .data_dir()
            .join("mount-revocations")
            .join(format!("{}-{other}.json", mount.id));
        super::journal::durable_write(&path, &serde_json::to_vec(&json!({"version":1,"owner":owner,"mount":mount.id,"user":other,"write":null,"vms":[row.id]})).unwrap()).unwrap();
        if committed {
            firemage_queries::revoke_mount_grant(&runtime.db, &owner, &mount.id, &other)
                .await
                .unwrap();
        }
        assert!(runtime.update_journal(&row.id).unwrap().is_none());
        runtime.recover_mount_revocations().await.unwrap();
        let journal = runtime.update_journal(&row.id).unwrap().unwrap();
        let row = firemage_queries::vm(&runtime.db, &other, &row.id)
            .await
            .unwrap();
        let spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
        assert!(spec.mounts.is_empty());
        assert!(journal.before.is_empty());
        assert_eq!(
            journal.after,
            firemage_wire::vm_spec_revision(&spec).unwrap()
        );
        assert!(journal.error.is_some());
        assert!(!path.exists());
        server.abort();
    }
}

#[tokio::test]
async fn proxy_listener_port_requires_restart_before_inline_import_or_live_name_commit() {
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let row = with_test_network(&runtime, &owner, row).await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let status = runtime.update_status(&owner, &row.id).await.unwrap();
    let capability = status
        .fields
        .iter()
        .find(|field| field.field == "egress_http_port")
        .unwrap();
    assert_eq!(capability.mode, firemage_wire::VmUpdateMode::Restart);
    assert!(capability.reason.as_ref().unwrap().contains("boot"));
    for inline in [false, true] {
        let mut candidate = before.clone();
        candidate.name = "must-not-commit".into();
        if inline {
            candidate.egress = Some(serde_json::from_value(json!({"http":{"port":9128}})).unwrap());
        } else {
            candidate.egress_http_port = 9128;
        }
        let changes = firemage_wire::vm_changed_fields(&before, &candidate).unwrap();
        assert!(
            changes
                .iter()
                .any(|field| field.field == "egress_http_port" && field.requires_restart)
        );
        let error = runtime
            .update(&owner, &row.id, candidate)
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Requires restart: egress_http_port"),
            "{error:#}"
        );
        assert_eq!(
            firemage_queries::vm(&runtime.db, &owner, &row.id)
                .await
                .unwrap()
                .spec,
            row.spec
        );
        assert!(
            firemage_queries::egress_policies(&runtime.db, Some(&owner))
                .await
                .unwrap()
                .is_empty()
        );
        assert!(runtime.update_journal(&row.id).unwrap().is_none());
    }
    let mut policy_change = before.clone();
    policy_change.egress = Some(serde_json::from_value(json!({"http":{"port":3128,"rules":[{"host":"example.com","connection":{"route":{"mode":"direct"}}}]}})).unwrap());
    assert!(
        firemage_wire::vm_changed_fields(&before, &policy_change)
            .unwrap()
            .iter()
            .all(|field| !field.requires_restart)
    );
    policy_change.egress = None;
    policy_change.egress_policies = vec![uuid::Uuid::new_v4().to_string()].into();
    assert!(
        firemage_wire::vm_changed_fields(&before, &policy_change)
            .unwrap()
            .iter()
            .all(|field| !field.requires_restart)
    );
    server.abort();
}

// A deferred edit saves nothing, so retrying a changed inline policy leaves no unused policy.
#[tokio::test]
async fn a_deferred_inline_egress_edit_keeps_no_imported_policy() {
    use std::os::unix::fs::MetadataExt;
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let row = with_test_network(&runtime, &owner, row).await;
    let socket = std::fs::metadata(&row.socket).unwrap();
    let directory = runtime.directory(&row.id);
    std::fs::create_dir_all(&directory).unwrap();
    let intent = json!({"pid":row.pid, "process_start":row.process_start,
        "socket_device":socket.dev(), "socket_inode":socket.ino()});
    crate::edit::durable_write(
        &directory.join("shutdown-request.json"),
        &serde_json::to_vec(&intent).unwrap(),
    )
    .unwrap();
    let mut candidate: VmSpec = serde_json::from_str(&row.spec).unwrap();
    candidate.egress = Some(serde_json::from_value(json!({"http":{"port":3128,"rules":[{"host":"example.com","connection":{"route":{"mode":"direct"}}}]}})).unwrap());
    for _ in 0..2 {
        let error = runtime
            .update(&owner, &row.id, candidate.clone())
            .await
            .unwrap_err();
        assert!(error.is::<super::VmUpdateDeferred>(), "{error:#}");
    }
    assert!(
        firemage_queries::egress_policies(&runtime.db, Some(&owner))
            .await
            .unwrap()
            .is_empty()
    );
    server.abort();
}

async fn with_test_network(
    runtime: &Runtime,
    owner: &str,
    row: firemage_orm::vms::Model,
) -> firemage_orm::vms::Model {
    let network = runtime.create_network(owner, serde_json::from_value(json!({
        "name":"live-network", "subnet":"10.42.0.0/24", "gateway":"10.42.0.1", "policy":{"mode":"firemage-only"}
    })).unwrap()).await.unwrap();
    let mut spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
    spec.network = Some(
        serde_json::from_value(
            json!({"network":network.id,"address":"10.42.0.2","mac":"02:00:00:00:00:02"}),
        )
        .unwrap(),
    );
    std::fs::write(
        std::path::Path::new(&row.socket)
            .parent()
            .unwrap()
            .join("vmm.json"),
        serde_json::to_vec(&json!({"network-interfaces":[{
            "iface_id":"eth0", "host_dev_name":firemage_network::identifiers(&row.id).unwrap().0,
            "guest_mac":spec.network.as_ref().unwrap().mac().unwrap()
        }]}))
        .unwrap(),
    )
    .unwrap();
    firemage_queries::update_vm_spec_live(
        &runtime.db,
        row,
        spec.name.clone(),
        serde_json::to_string(&spec).unwrap(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn mixed_boot_edit_rejects_before_catalog_import_and_equivalent_network_name_is_live() {
    let (_directory, runtime, owner, row, server) = live_fixture().await;
    let row = with_test_network(&runtime, &owner, row).await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    for environment in [false, true] {
        let mut candidate = before.clone();
        candidate.name = "must-not-commit".into();
        candidate.egress = Some(
            serde_json::from_value(json!({"http":{"rules":[{
                "host":"example.com", "connection":{"route":{"mode":"direct"}}
            }]}}))
            .unwrap(),
        );
        let field = if environment {
            candidate
                .environment
                .insert("KEY".into(), EnvironmentValue::Plain("changed".into()));
            "environment"
        } else {
            candidate.memory_mib += 128;
            "memory_mib"
        };
        let error = runtime
            .update(&owner, &row.id, candidate)
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("Requires restart: {field}")),
            "{error:#}"
        );
        assert!(
            firemage_queries::egress_policies(&runtime.db, Some(&owner))
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            firemage_queries::upstream_proxies(&runtime.db, Some(&owner))
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            firemage_queries::vm(&runtime.db, &owner, &row.id)
                .await
                .unwrap()
                .spec,
            row.spec
        );
        assert!(runtime.update_journal(&row.id).unwrap().is_none());
    }
    let mut equivalent = before.clone();
    equivalent.name = "renamed".into();
    equivalent.network.as_mut().unwrap().network = "live-network".into();
    let saved = runtime.update(&owner, &row.id, equivalent).await.unwrap();
    assert_eq!(saved.state, VmState::Running);
    assert_eq!(
        serde_json::to_value(&saved.spec.network).unwrap(),
        serde_json::to_value(&before.network).unwrap()
    );
    assert_eq!(saved.spec.name, "renamed");
    // Omitted address and MAC inherit the stored ones, so a live rename stays live.
    let mut omitted = before.clone();
    omitted.name = "omitted".into();
    omitted.network = Some(firemage_wire::NetworkAttachment::unassigned(
        "live-network".into(),
    ));
    let saved = runtime.update(&owner, &row.id, omitted).await.unwrap();
    assert_eq!(saved.state, VmState::Running);
    assert_eq!(
        serde_json::to_value(&saved.spec.network).unwrap(),
        serde_json::to_value(&before.network).unwrap()
    );
    server.abort();
}

#[tokio::test]
async fn external_vm_rename_preserves_live_state_without_adopting_a_process() {
    for state in ["Running", "Paused"] {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("external.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let app =
            axum::Router::new().fallback(move || async move { axum::Json(json!({"state":state})) });
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "external-editor".into(), None, true, None)
            .await
            .unwrap()
            .id;
        let runtime = Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                allow_external_vms: Some(true),
                external_socket_roots: Some(vec![directory.path().into()]),
                ..Default::default()
            },
        );
        let before: VmSpec = serde_json::from_value(json!({"name":"external", "kind":"persistent", "socket":socket,"security":{"mode":"external"}})).unwrap();
        let row = firemage_queries::insert_vm(
            &runtime.db,
            &owner,
            &before.name,
            serde_json::to_string(&before).unwrap(),
            socket.to_str().unwrap().into(),
        )
        .await
        .unwrap();
        let revision = firemage_wire::vm_spec_revision(&before).unwrap();
        let mut candidate = before;
        candidate.name = "renamed".into();
        let saved = runtime
            .update_if_match(&owner, &row.id, candidate, Some(&revision))
            .await
            .unwrap();
        assert_eq!(
            saved.state,
            if state == "Running" {
                VmState::Running
            } else {
                VmState::Paused
            }
        );
        assert_eq!(saved.spec.name, "renamed");
        let row = firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap();
        assert!(row.pid.is_none() && row.process_start.is_none());
        assert!(runtime.update_journal(&row.id).unwrap().is_none());
        server.abort();
    }
}

#[tokio::test]
async fn retrying_an_unchanged_policy_reconciles_pending_egress_instead_of_reporting_success() {
    let (_dir, runtime, owner, row, server) = live_fixture().await;
    runtime.mark_egress_pending(&row.id).unwrap();
    let error = runtime
        .assign_egress_policy(&owner, &row.id, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("network interface"), "{error:#}");
    assert!(runtime.egress_pending(&row.id).exists());
    server.abort();
}
