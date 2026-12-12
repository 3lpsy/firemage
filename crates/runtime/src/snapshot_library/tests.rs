use crate::Runtime;
use firemage_wire::{SnapshotManifest, SnapshotUpload};
use serde_json::json;

fn archive(path: &std::path::Path) -> std::path::PathBuf {
    archive_with_policy(path, serde_json::Value::Null)
}
fn archive_with_policy(path: &std::path::Path, policy: serde_json::Value) -> std::path::PathBuf {
    let stage = tempfile::tempdir_in(path).unwrap();
    for name in ["state.bin", "kernel", "rootfs.ext4"] {
        std::fs::write(stage.path().join(name), name).unwrap();
    }
    firemage_snapshots::create_private(&stage.path().join("memory.bin"))
        .unwrap()
        .set_len(64 * 1024 * 1024)
        .unwrap();
    let files = ["state.bin", "memory.bin", "kernel", "rootfs.ext4"]
        .into_iter()
        .map(|name| (name.to_owned(), json!({"size_bytes":0,"sha256":""})))
        .collect::<serde_json::Map<_, _>>();
    let mut manifest = json!({
        "version":1,"source_vm_name":"original","architecture":std::env::consts::ARCH,"firecracker_version":"1.16.1",
        "spec":{"name":"original","memory_mib":64,"egress":policy}, "network":null,"gateway_mac":null,"files":files
    });
    if !manifest["spec"]["egress"].is_null() {
        manifest["spec"]["network"] =
            json!({"network":"snapshot-net", "address":"10.42.0.2", "mac":"02:00:00:00:42:02"});
        manifest["network"] = json!({"name":"snapshot-net", "subnet":"10.42.0.0/24", "gateway":"10.42.0.1", "policy":{"mode":"firemage-only"}});
        manifest["gateway_mac"] = json!("02:00:00:00:42:01");
    }
    let manifest: SnapshotManifest = serde_json::from_value(manifest).unwrap();
    let output = path.join(format!("{}.fmsnap", uuid::Uuid::new_v4()));
    firemage_snapshots::pack(stage.path(), manifest, &output, 128 * 1024 * 1024).unwrap();
    output
}

#[tokio::test]
async fn catalog_scopes_ownership_verifies_integrity_and_retains_or_deletes_vm_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = firemage_queries::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let input = |alias: &str| SnapshotUpload {
        alias: alias.into(),
        trusted: false,
    };
    let upload = runtime
        .import_snapshot(&owner, input("uploaded"), &archive(dir.path()))
        .await
        .unwrap();
    assert!(upload.source_vm_id.is_none());
    assert!(!upload.trusted);
    assert!(runtime.snapshots(&other).await.unwrap().is_empty());
    assert!(runtime.snapshot_download(&other, &upload.id).await.is_err());
    assert!(runtime.trust_snapshot(&other, &upload.id).await.is_err());
    assert!(runtime.delete_snapshot(&other, &upload.id).await.is_err());
    let target = tempfile::tempdir().unwrap();
    assert!(
        runtime
            .verified_snapshot(&owner, &upload.id, target.path())
            .await
            .unwrap_err()
            .to_string()
            .contains("trusted")
    );
    assert!(
        runtime
            .import_snapshot(&owner, input("uploaded"), &archive(dir.path()))
            .await
            .is_err()
    );
    runtime.trust_snapshot(&owner, &upload.id).await.unwrap();
    runtime
        .verified_snapshot(&owner, &upload.id, target.path())
        .await
        .unwrap();
    let bundle = runtime
        .snapshot_directory()
        .unwrap()
        .join(format!("{}.fmsnap", upload.id));
    let old = std::fs::read(&bundle).unwrap();
    std::fs::write(&bundle, b"tampered").unwrap();
    assert!(
        runtime
            .verified_snapshot(&owner, &upload.id, tempfile::tempdir().unwrap().path())
            .await
            .unwrap_err()
            .to_string()
            .contains("integrity")
    );
    std::fs::write(&bundle, old).unwrap();
    for delete_snapshots in [false, true] {
        let vm = runtime
            .define(
                &owner,
                serde_json::from_value(json!({"name":format!("origin-{delete_snapshots}")}))
                    .unwrap(),
            )
            .await
            .unwrap();
        let source = archive(dir.path());
        let manifest =
            firemage_snapshots::inspect(&source, runtime.config.snapshot_max_bytes()).unwrap();
        let saved = runtime
            .publish_snapshot(
                &owner,
                &format!("saved-{delete_snapshots}"),
                Some(&vm.id),
                true,
                &source,
                manifest,
            )
            .await
            .unwrap();
        runtime
            .delete_with_snapshots(&owner, &vm.id, delete_snapshots)
            .await
            .unwrap();
        assert_eq!(
            runtime.snapshot(&owner, &saved.id).await.is_err(),
            delete_snapshots
        );
        assert_eq!(
            runtime
                .snapshot_directory()
                .unwrap()
                .join(format!("{}.fmsnap", saved.id))
                .exists(),
            !delete_snapshots
        );
    }
    assert!(runtime.snapshot(&owner, &upload.id).await.is_ok());
    runtime.delete_snapshot(&owner, &upload.id).await.unwrap();
    assert!(!bundle.exists());
}

// A restore that fails before any VMM starts rolls back and keeps the VM's prior state.
#[tokio::test]
async fn restore_failing_before_launch_keeps_the_prior_state_and_disks() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    // A missing jailer executable fails the launch before anything is spawned.
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            jailer: Some(dir.path().join("missing-jailer")),
            ..Default::default()
        },
    );
    let input = SnapshotUpload {
        alias: "saved".into(),
        trusted: false,
    };
    let saved = runtime
        .import_snapshot(&owner, input, &archive(dir.path()))
        .await
        .unwrap();
    runtime.trust_snapshot(&owner, &saved.id).await.unwrap();
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"target","memory_mib":64})).unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner, &vm.id).await.unwrap();
    firemage_queries::set_vm_state(&db, row, "stopped", None, None)
        .await
        .unwrap();
    std::fs::create_dir_all(runtime.directory(&vm.id)).unwrap();
    std::fs::write(runtime.directory(&vm.id).join("rootfs.ext4"), b"original").unwrap();
    assert!(
        runtime
            .restore_snapshot(&owner, &vm.id, &saved.id)
            .await
            .is_err()
    );
    let row = firemage_queries::vm(&db, &owner, &vm.id).await.unwrap();
    assert_eq!(row.state, "stopped");
    assert!(row.error.is_some());
    assert_eq!(
        std::fs::read(runtime.directory(&vm.id).join("rootfs.ext4")).unwrap(),
        b"original"
    );
}

#[tokio::test]
async fn legacy_snapshot_routes_migrate_twice_without_rewriting_archive_or_owner() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        egress_upstream: Some(
            serde_json::from_value(json!({"url":"http://proxy.example.com:3128", "dns":"proxy"}))
                .unwrap(),
        ),
        ..Default::default()
    };
    let runtime = Runtime::new(db.clone(), config);
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"old-source"})).unwrap(),
        )
        .await
        .unwrap();
    let source = archive_with_policy(
        directory.path(),
        json!({"http":{"rules":[{"host":"example.com", "scheme":"https"}]}}),
    );
    let manifest =
        firemage_snapshots::inspect(&source, runtime.config.snapshot_max_bytes()).unwrap();
    let saved = runtime
        .publish_snapshot(&owner, "saved", Some(&vm.id), true, &source, manifest)
        .await
        .unwrap();
    runtime
        .delete_with_snapshots(&owner, &vm.id, false)
        .await
        .unwrap();
    let archive = runtime
        .snapshot_directory()
        .unwrap()
        .join(format!("{}.fmsnap", saved.id));
    let hash_before =
        firemage_snapshots::hash_file(&archive, runtime.config.snapshot_max_bytes()).unwrap();
    let row_before = firemage_queries::snapshot(&db, &owner, &saved.id)
        .await
        .unwrap();
    let path = directory.path().join("config.toml");
    firemage_config::write_private(&path, b"[server]\n").unwrap();
    let summary = runtime
        .plan_outbound_migration()
        .await
        .unwrap()
        .redacted_summary()
        .unwrap();
    assert!(summary.contains("global proxy -> proxy"));
    assert!(!summary.contains("proxy.example.com"));
    runtime.stage_outbound_migration(&path).await.unwrap();
    runtime.resume_outbound_migration(&path).await.unwrap();
    runtime.resume_outbound_migration(&path).await.unwrap();
    let migrated = Runtime::new(
        db.clone(),
        firemage_config::read(&path, true).unwrap().server,
    );
    let mut selected = None;
    for _ in 0..2 {
        let destination = tempfile::tempdir().unwrap();
        let mut manifest = migrated
            .verified_snapshot(&owner, &saved.id, destination.path())
            .await
            .unwrap();
        migrated
            .apply_snapshot_route_migration(&owner, &saved.id, &mut manifest)
            .await
            .unwrap();
        let policy = manifest.spec.egress.unwrap();
        let route = policy.http.unwrap().rules[0].connection.clone().unwrap();
        assert!(matches!(
            &route.route,
            firemage_wire::OutboundRoute::Proxy { .. }
        ));
        assert_eq!(route.dns, Some(firemage_wire::DestinationDns::Proxy));
        let firemage_wire::OutboundRoute::Proxy { proxy } = &route.route else {
            unreachable!()
        };
        let grants = migrated.config.outbound_dns_delegations.as_deref().unwrap();
        assert!(grants.iter().any(|grant| grant.owner
            == firemage_config::GrantOwner::Id(owner.clone())
            && grant.proxy == firemage_config::GrantProxy::Id(proxy.clone())
            && grant.is_host_allowed("example.com")));
        assert!(
            !grants
                .iter()
                .any(|grant| grant.is_host_allowed("other.example"))
        );
        if let Some(previous) = &selected {
            assert_eq!(previous, &route);
        }
        selected = Some(route);
    }
    assert_eq!(
        firemage_snapshots::hash_file(&archive, migrated.config.snapshot_max_bytes()).unwrap(),
        hash_before
    );
    assert_eq!(
        firemage_queries::snapshot(&db, &owner, &saved.id)
            .await
            .unwrap()
            .manifest,
        row_before.manifest
    );
    let proxies = firemage_queries::upstream_proxies(&db, Some(&owner))
        .await
        .unwrap();
    assert!(
        firemage_queries::delete_upstream_proxy(&db, &owner, &proxies[0].id)
            .await
            .unwrap_err()
            .is::<firemage_queries::CatalogInUse>()
    );
    assert_eq!(
        firemage_queries::upstream_proxies(&db, Some(&owner))
            .await
            .unwrap()
            .len(),
        1
    );
    migrated.delete_snapshot(&owner, &saved.id).await.unwrap();
    firemage_queries::delete_upstream_proxy(&db, &owner, &proxies[0].id)
        .await
        .unwrap();
}

mod commit_recovery;
mod resource_restore;
mod restore;
mod vm_log;
