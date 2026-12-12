use crate::Runtime;
use firemage_mount_types::GuestAttachmentConfig;
use firemage_wire::{MountDefinition, MountUpdate, VmSpec};
use serde_json::json;
use std::path::Path;

/// A runtime that allows remote mounts, its owner, and a remote mount that ignores nothing.
pub(super) async fn fixture(directory: &Path) -> (Runtime, String, firemage_orm::mounts::Model) {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "mount-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.into()),
            allow_trusted_vms: Some(true),
            mount_policy: Some(firemage_config::MountHostPolicy {
                allow_remote: true,
                worker_uid: Some(65534),
                worker_gid: Some(65534),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let mount = runtime
        .create_mount(&owner, definition("workstation", &[]))
        .await
        .unwrap();
    (runtime, owner, mount)
}

pub(super) fn definition(endpoint: &str, ignore: &[&str]) -> MountDefinition {
    serde_json::from_value(json!({
        "name": "checkout", "source": {"kind": "remote", "endpoint_id": endpoint}, "ignore": ignore
    }))
    .unwrap()
}

pub(super) fn update(revision: u64, definition: MountDefinition) -> MountUpdate {
    MountUpdate {
        revision,
        definition,
    }
}

/// A managed-init VM named `name` that attaches `mount`, recorded in `state`.
pub(super) async fn attached_vm(
    runtime: &Runtime,
    (owner, name): (&str, &str),
    mount: &str,
    socket: &Path,
    state: &str,
) -> firemage_orm::vms::Model {
    let spec = json!({
        "name": name, "security": {"mode": "trusted"}, "mount_init": "managed-v1",
        "mounts": [{"mount_id": mount, "guest_path": "/workspace", "direction": "bidirectional"}]
    });
    let row = firemage_queries::insert_vm(
        &runtime.db,
        owner,
        name,
        spec.to_string(),
        socket.to_str().unwrap().into(),
    )
    .await
    .unwrap();
    firemage_queries::set_vm_state(&runtime.db, row, state, None, None)
        .await
        .unwrap()
}

#[tokio::test]
async fn stopped_references_allow_updates_that_the_next_start_uses() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, owner, mount) = fixture(directory.path()).await;
    let socket = directory.path().join("absent.sock");
    let vm = attached_vm(&runtime, (&owner, "user"), &mount.id, &socket, "failed").await;
    let updated = runtime
        .update_mount(
            &owner,
            &mount.id,
            update(1, definition("workstation", &["tmp"])),
        )
        .await
        .unwrap();
    assert_eq!(updated.revision, 2);
    // The next start seeds the guest from the current definition.
    let spec: VmSpec = serde_json::from_str(&vm.spec).unwrap();
    let files = runtime.seed_files(&owner, &spec).await.unwrap();
    let mounts = files
        .iter()
        .find(|file| file.path == "firemage/mounts.json")
        .unwrap();
    let bindings: Vec<GuestAttachmentConfig> = serde_json::from_str(&mounts.content).unwrap();
    assert_eq!(bindings[0].ignore, ["tmp"]);
}

#[tokio::test]
async fn referenced_mounts_still_refuse_deletes_and_new_sources() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, owner, mount) = fixture(directory.path()).await;
    let socket = directory.path().join("absent.sock");
    attached_vm(&runtime, (&owner, "user"), &mount.id, &socket, "stopped").await;
    let deleted = runtime.delete_mount(&owner, &mount.id).await.unwrap_err();
    assert_eq!(
        deleted.to_string(),
        "detach VMs before stopping a mount worker"
    );
    let moved = runtime
        .update_mount(&owner, &mount.id, update(1, definition("laptop", &[])))
        .await
        .unwrap_err();
    assert!(
        moved.to_string().contains("source identity cannot change"),
        "{moved}"
    );
}

/// Serves a fake Firecracker API at `socket` that always reports `Running`.
pub(super) fn running_vmm(socket: &Path) -> tokio::task::JoinHandle<()> {
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    let app = axum::Router::new().fallback(|| async { axum::Json(json!({"state":"Running"})) });
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    })
}

#[tokio::test]
async fn running_references_refuse_non_ignore_updates_and_name_them() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, owner, mount) = fixture(directory.path()).await;
    // A grantee's VM is named only by id to the mount owner.
    let grantee = firemage_queries::add_user(&runtime.db, "grantee".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let grant = firemage_wire::MountGrant {
        user_id: grantee.clone(),
        write: true,
    };
    firemage_queries::set_mount_grant(&runtime.db, &owner, &mount.id, &grant)
        .await
        .unwrap();
    let pid = std::process::id() as i32;
    let mut servers = Vec::new();
    let mut vms = Vec::new();
    for (user, name) in [(owner.as_str(), "user"), (grantee.as_str(), "private")] {
        let socket = directory.path().join(format!("{name}.sock"));
        servers.push(running_vmm(&socket));
        let vm = attached_vm(&runtime, (user, name), &mount.id, &socket, "running").await;
        let identity = firemage_runtime_process::identity(pid).unwrap();
        firemage_queries::set_process(&runtime.db, &vm.id, pid, identity)
            .await
            .unwrap();
        vms.push(vm);
    }
    let mut changed = definition("workstation", &["tmp"]);
    changed.conflict_policy = firemage_mount_types::ConflictPolicy::VmWins;
    let refused = runtime
        .update_mount(&owner, &mount.id, update(1, changed))
        .await
        .unwrap_err()
        .to_string();
    // VMs are listed in id order.
    let (own, other) = (&vms[0].id, &vms[1].id);
    let mut labels = [
        (own, "user (running)".to_owned()),
        (other, format!("{other} (running)")),
    ];
    labels.sort();
    let labels: Vec<_> = labels.into_iter().map(|(_, label)| label).collect();
    assert_eq!(
        refused,
        format!(
            "stop VMs using this mount before changing it: {}",
            labels.join(", ")
        )
    );
    // Saving the definition unchanged neither stops the worker nor needs stopped VMs.
    let unchanged = runtime
        .update_mount(&owner, &mount.id, update(1, definition("workstation", &[])))
        .await
        .unwrap();
    assert_eq!(unchanged.revision, 1);
    servers.iter().for_each(|server| server.abort());
}

#[tokio::test]
async fn interrupted_ignore_catalog_update_recovers_both_sides_of_commit() {
    for commit in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, owner, mount) = fixture(directory.path()).await;
        let mut rows = Vec::new();
        for name in ["first", "second"] {
            let socket = directory.path().join(format!("{name}.sock"));
            rows.push(attached_vm(&runtime, (&owner, name), &mount.id, &socket, "stopped").await);
        }
        let candidate = definition("workstation", &["cache"]);
        let journal = runtime
            .begin_catalog_update(
                "mount-ignore",
                &mount.id,
                &owner,
                mount.spec.clone(),
                serde_json::to_string(&candidate).unwrap(),
                &rows,
            )
            .unwrap();
        assert!(runtime.ensure_mount_catalog_ready(&mount.id).is_err());
        let mut other = candidate.clone();
        other.conflict_policy = firemage_mount_types::ConflictPolicy::VmWins;
        assert!(
            runtime
                .update_mount(&owner, &mount.id, update(1, other))
                .await
                .unwrap_err()
                .to_string()
                .contains("pending")
        );
        if commit {
            firemage_queries::update_mount(
                &runtime.db,
                &owner,
                &mount.id,
                &update(1, candidate),
                &mount.source_identity,
                &rows.iter().map(|row| row.id.clone()).collect(),
            )
            .await
            .unwrap();
        }
        // A fresh runtime reads only durable state, as after a daemon restart.
        let reopened = Runtime::new(runtime.db.clone(), runtime.config.clone());
        reopened.recover_catalog_updates().await.unwrap();
        assert!(reopened.catalog_updates().unwrap().is_empty());
        assert_eq!(
            reopened.pending_ignore_patterns(&mount.id).unwrap().len(),
            usize::from(commit)
        );
        assert!(reopened.ensure_mount_catalog_ready(&mount.id).is_ok());
        let actual = firemage_queries::mount_owned(&runtime.db, &owner, &mount.id)
            .await
            .unwrap();
        assert_eq!(
            actual.spec,
            if commit {
                journal.after
            } else {
                journal.before
            }
        );
    }
}

#[tokio::test]
async fn stopped_ignore_toggles_preserve_every_rule_set_until_worker_applies_them() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, owner, mount) = fixture(directory.path()).await;
    let first = definition("workstation", &["cache", "build/*"]);
    let changed = runtime
        .update_mount(&owner, &mount.id, update(1, first))
        .await
        .unwrap();
    runtime
        .update_mount(
            &owner,
            &mount.id,
            update(changed.revision as u64, definition("workstation", &[])),
        )
        .await
        .unwrap();
    let reopened = Runtime::new(runtime.db.clone(), runtime.config.clone());
    assert_eq!(
        reopened
            .pending_ignore_patterns(&mount.id)
            .unwrap()
            .into_iter()
            .map(|filter| filter.ignore)
            .collect::<Vec<_>>(),
        vec![vec!["cache".to_string(), "build/*".into()], vec![]]
    );
    reopened.finish_ignore_transitions(&mount.id).unwrap();
    assert!(
        reopened
            .pending_ignore_patterns(&mount.id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn include_changes_and_legacy_pending_rules_preserve_explicit_empty_selection() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, owner, mount) = fixture(directory.path()).await;
    let mut narrowed = definition("workstation", &["private"]);
    narrowed.include = Vec::new();
    narrowed.conflict_policy = firemage_mount_types::ConflictPolicy::VmWins;
    let changed = runtime
        .update_mount(&owner, &mount.id, update(1, narrowed.clone()))
        .await
        .unwrap();
    assert_eq!(
        runtime.pending_ignore_patterns(&mount.id).unwrap(),
        [narrowed.filter()]
    );
    runtime
        .update_mount(
            &owner,
            &mount.id,
            update(changed.revision as u64, definition("workstation", &[])),
        )
        .await
        .unwrap();
    assert_eq!(
        runtime.pending_ignore_patterns(&mount.id).unwrap()[0].include,
        Vec::<String>::new()
    );
    let path = directory
        .path()
        .join("mount-ignore-updates")
        .join(&mount.id);
    std::fs::write(
        &path,
        serde_json::to_vec(
            &json!([{"operation":uuid::Uuid::new_v4().to_string(),"patterns":["legacy"]}]),
        )
        .unwrap(),
    )
    .unwrap();
    let legacy = runtime.pending_ignore_patterns(&mount.id).unwrap();
    assert_eq!(legacy[0].include, ["**"]);
    assert_eq!(legacy[0].ignore, ["legacy"]);
    runtime.delete_mount(&owner, &mount.id).await.unwrap();
    assert!(!path.exists());
}

mod ignore;
