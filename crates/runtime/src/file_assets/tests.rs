use crate::Runtime;
use base64::Engine;
use firemage_wire::{FileAssetReplace, FileAssetUpload, VmSpec, VmState};
use serde_json::json;

pub(super) async fn fixture() -> (tempfile::TempDir, Runtime, String, String) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut owners = Vec::new();
    for name in ["owner", "other"] {
        owners.push(
            firemage_queries::add_user(&db, name.into(), None, true, None)
                .await
                .unwrap()
                .id,
        );
    }
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            asset_dir: Some(directory.path().join("assets")),
            kernel_dir: Some(directory.path().join("kernels")),
            ..Default::default()
        },
    );
    (directory, runtime, owners.remove(0), owners.remove(0))
}

pub(super) fn upload(alias: &str) -> FileAssetUpload {
    FileAssetUpload {
        alias: alias.into(),
        filename: "config.json".into(),
    }
}

fn attached(id: &str) -> VmSpec {
    serde_json::from_value(json!({
        "name": "review",
        "attachments": [{"asset_id": id, "destination": "/root/.config/review.json",
                         "uid": 1000, "gid": 1001, "mode": 384}]
    }))
    .unwrap()
}

#[tokio::test]
async fn aliases_are_unique_per_owner_and_vm_references_survive_rename() {
    let (_directory, runtime, owner, other) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("config"), vec![1, 2])
        .await
        .unwrap();
    assert!(
        runtime
            .upload_file_asset(&owner, upload("config"), vec![])
            .await
            .is_err()
    );
    runtime
        .upload_file_asset(&other, upload("config"), vec![])
        .await
        .unwrap();
    assert_eq!(runtime.file_assets(&owner).await.unwrap().len(), 1);
    assert!(runtime.file_asset_content(&other, &asset.id).await.is_err());
    assert!(
        runtime
            .alias_file_asset(&other, &asset.id, "stolen")
            .await
            .is_err()
    );
    assert!(runtime.delete_file_asset(&other, &asset.id).await.is_err());
    assert!(runtime.define(&other, attached(&asset.id)).await.is_err());

    let vm = runtime.define(&owner, attached(&asset.id)).await.unwrap();
    assert_eq!(vm.state, VmState::Defined);
    let renamed = runtime
        .alias_file_asset(&owner, &asset.id, "review-config")
        .await
        .unwrap();
    assert_eq!(renamed.id, asset.id);
    assert_eq!(renamed.vm_count, 1);
    assert!(runtime.delete_file_asset(&owner, &asset.id).await.is_err());
    let mut spec = vm.spec;
    spec.attachments.clear();
    runtime.update(&owner, &vm.id, spec).await.unwrap();
    runtime.delete_file_asset(&owner, &asset.id).await.unwrap();
    assert!(runtime.file_assets(&owner).await.unwrap().is_empty());
    assert!(!runtime.config.asset_dir().join(&asset.id).exists());
}

#[tokio::test]
async fn seed_preserves_binary_content_destination_and_permissions_and_rejects_tampering() {
    let (_directory, runtime, owner, other) = fixture().await;
    let bytes = vec![0, 255, 128, b'\n'];
    let asset = runtime
        .upload_file_asset(&owner, upload("binary"), bytes.clone())
        .await
        .unwrap();
    let spec = attached(&asset.id);
    let files = runtime.seed_files(&owner, &spec).await.unwrap();
    assert_eq!(files.len(), 1);
    let file = &files[0];
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(&file.content)
            .unwrap(),
        bytes
    );
    assert_eq!(
        file.destination.as_deref(),
        Some("/root/.config/review.json")
    );
    assert_eq!((file.uid, file.gid, file.mode), (1000, 1001, 0o600));
    assert!(runtime.seed_files(&other, &spec).await.is_err());
    std::fs::write(runtime.config.asset_dir().join(&asset.id), [1, 2, 3, 4]).unwrap();
    assert!(
        runtime
            .seed_files(&owner, &spec)
            .await
            .unwrap_err()
            .to_string()
            .contains("changed on disk")
    );
}

#[tokio::test]
async fn attachment_destinations_are_validated_on_create_and_edit() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("config"), vec![])
        .await
        .unwrap();
    let vm = runtime.define(&owner, attached(&asset.id)).await.unwrap();
    for destination in [
        "relative",
        "/root/../etc/config",
        "/proc/config",
        "/firemage/input/config",
    ] {
        let mut spec = attached(&asset.id);
        spec.attachments[0].destination = destination.into();
        assert!(
            runtime.define(&owner, spec.clone()).await.is_err(),
            "{destination}"
        );
        assert!(
            runtime.update(&owner, &vm.id, spec).await.is_err(),
            "{destination}"
        );
    }
    let mut spec = attached(&asset.id);
    spec.attachments.push(spec.attachments[0].clone());
    assert!(runtime.define(&owner, spec).await.is_err());
    let mut spec = attached(&asset.id);
    spec.attachments[0].mode = 0o4755;
    assert!(runtime.define(&owner, spec).await.is_err());
}

#[tokio::test]
async fn attachment_creation_and_asset_deletion_cannot_leave_a_dangling_reference() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("config"), vec![])
        .await
        .unwrap();
    let (created, deleted) = tokio::join!(
        runtime.define(&owner, attached(&asset.id)),
        runtime.delete_file_asset(&owner, &asset.id)
    );
    assert_ne!(created.is_ok(), deleted.is_ok());
    assert_eq!(
        created.is_ok(),
        runtime.config.asset_dir().join(&asset.id).exists()
    );
}

#[tokio::test]
async fn configured_limit_applies_to_uploads_reads_and_attachment_files() {
    let (_directory, mut runtime, owner, _) = fixture().await;
    runtime.config.asset_max_bytes = Some(4);
    let asset = runtime
        .upload_file_asset(&owner, upload("boundary"), vec![1, 2, 3, 4])
        .await
        .unwrap();
    assert!(
        runtime
            .upload_file_asset(&owner, upload("too-large"), vec![0; 5])
            .await
            .is_err()
    );
    assert_eq!(
        runtime.file_asset_content(&owner, &asset.id).await.unwrap(),
        [1, 2, 3, 4]
    );
    let mut spec = attached(&asset.id);
    spec.userdata = Some("echo ready".into());
    assert_eq!(runtime.seed_files(&owner, &spec).await.unwrap().len(), 1);
    std::fs::write(runtime.config.asset_dir().join(&asset.id), [0; 5]).unwrap();
    assert!(runtime.file_asset_content(&owner, &asset.id).await.is_err());
    assert!(
        runtime
            .validate_asset_attachments(&owner, &spec)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn full_size_assets_fit_boot_budget_without_large_test_allocations() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("large"), vec![])
        .await
        .unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(runtime.config.asset_dir().join(&asset.id))
        .unwrap();
    file.set_len(runtime.config.asset_max_bytes()).unwrap();
    firemage_queries::delete_file_asset(&runtime.db, &owner, &asset.id)
        .await
        .unwrap();
    firemage_queries::insert_file_asset(
        &runtime.db,
        firemage_orm::file_assets::Model {
            id: asset.id.clone(),
            owner_id: owner.clone(),
            alias: asset.alias,
            filename: asset.filename,
            storage_name: None,
            size_bytes: runtime.config.asset_max_bytes() as i64,
            sha256: asset.sha256,
            created_at: asset.created_at,
            updated_at: asset.updated_at,
        },
    )
    .await
    .unwrap();
    let mut spec = attached(&asset.id);
    spec.userdata = Some("echo ready".into());
    runtime
        .validate_asset_attachments(&owner, &spec)
        .await
        .unwrap();
    let mut second = spec.attachments[0].clone();
    second.destination = "/root/second-file".into();
    spec.attachments.push(second);
    assert!(
        runtime
            .validate_asset_attachments(&owner, &spec)
            .await
            .unwrap_err()
            .to_string()
            .contains("combined guest boot inputs exceed")
    );
}

#[tokio::test]
async fn lowering_upload_limit_still_allows_deleting_unreferenced_assets() {
    let (_directory, mut runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("old"), vec![0; 5])
        .await
        .unwrap();
    runtime.config.asset_max_bytes = Some(4);
    runtime.delete_file_asset(&owner, &asset.id).await.unwrap();
    assert!(runtime.file_assets(&owner).await.unwrap().is_empty());
    assert!(!runtime.config.asset_dir().join(asset.id).exists());
}

#[tokio::test]
async fn deleting_an_asset_whose_file_is_gone_still_removes_the_row() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("lost"), vec![1])
        .await
        .unwrap();
    std::fs::remove_file(runtime.config.asset_dir().join(&asset.id)).unwrap();
    runtime.delete_file_asset(&owner, &asset.id).await.unwrap();
    assert!(runtime.file_assets(&owner).await.unwrap().is_empty());
}

#[tokio::test]
async fn server_files_register_once_with_unique_aliases_and_keep_their_disk_names() {
    let (_directory, runtime, owner, other) = fixture().await;
    runtime
        .upload_file_asset(&owner, upload("config-json"), b"existing".to_vec())
        .await
        .unwrap();
    let foreign = runtime
        .upload_file_asset(&other, upload("foreign"), b"foreign".to_vec())
        .await
        .unwrap();
    let path = runtime.config.asset_dir().join("config.json");
    std::fs::write(&path, b"server file").unwrap();
    let rows = runtime.refresh_file_assets(&owner).await.unwrap();
    assert_eq!(rows.len(), 2);
    let imported = rows
        .iter()
        .find(|row| row.alias == "config-json-1")
        .unwrap();
    assert_eq!(imported.filename, "config.json");
    assert_eq!(
        runtime
            .file_asset_content(&owner, &imported.id)
            .await
            .unwrap(),
        b"server file"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"server file");
    assert!(
        runtime
            .file_asset_content(&owner, &foreign.id)
            .await
            .is_err()
    );
    assert_eq!(runtime.refresh_file_assets(&owner).await.unwrap(), rows);
    runtime
        .validate_asset_attachments(&owner, &attached(&imported.id))
        .await
        .unwrap();
    runtime
        .delete_file_asset(&owner, &imported.id)
        .await
        .unwrap();
    assert!(!path.exists());
    assert_eq!(runtime.refresh_file_assets(&owner).await.unwrap().len(), 1);
}

#[tokio::test]
async fn server_file_discovery_requires_admin_and_rejects_links() {
    let (directory, runtime, owner, _) = fixture().await;
    let reader = firemage_queries::add_user(&runtime.db, "reader".into(), None, false, None)
        .await
        .unwrap();
    std::fs::create_dir_all(runtime.config.asset_dir()).unwrap();
    let path = runtime.config.asset_dir().join("manual.txt");
    std::fs::write(&path, b"server file").unwrap();
    let outside = directory.path().join("private");
    std::fs::write(&outside, b"private").unwrap();
    std::os::unix::fs::symlink(&outside, runtime.config.asset_dir().join("linked")).unwrap();
    std::fs::hard_link(&outside, runtime.config.asset_dir().join("hardlinked")).unwrap();
    assert!(
        runtime
            .refresh_file_assets(&reader.id)
            .await
            .unwrap()
            .is_empty()
    );
    let rows = runtime.refresh_file_assets(&owner).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].alias, "manual-txt");
    assert!(
        runtime
            .refresh_file_assets(&reader.id)
            .await
            .unwrap()
            .is_empty()
    );
    let input = firemage_wire::FileAssetImport {
        auth: Default::default(),
        connection: Some(firemage_wire::OutboundConnection::direct()),
        alias: "remote".into(),
        filename: "file".into(),
        url: "https://127.0.0.1/private".into(),
        sha256: None,
    };
    assert!(runtime.import_file_asset(&owner, input).await.is_err());
    assert_eq!(runtime.refresh_file_assets(&owner).await.unwrap(), rows);
}

#[tokio::test]
async fn discovery_never_adopts_orphan_managed_uploads() {
    let (_directory, runtime, owner, other) = fixture().await;
    let registered = runtime
        .upload_file_asset(&owner, upload("registered"), b"owned".to_vec())
        .await
        .unwrap();
    let orphan = uuid::Uuid::new_v4().to_string();
    let path = runtime.config.asset_dir().join(&orphan);
    std::fs::write(&path, b"interrupted private upload").unwrap();
    std::fs::write(
        runtime.config.asset_dir().join("manual.txt"),
        b"server file",
    )
    .unwrap();

    let foreign = runtime.refresh_file_assets(&other).await.unwrap();
    assert_eq!(foreign.len(), 1);
    assert_eq!(foreign[0].filename, "manual.txt");
    assert_eq!(
        runtime.refresh_file_assets(&owner).await.unwrap(),
        vec![registered.clone()]
    );
    for admin in [&owner, &other] {
        assert!(runtime.file_asset_content(admin, &orphan).await.is_err());
    }
    assert_eq!(
        runtime
            .file_asset_content(&owner, &registered.id)
            .await
            .unwrap(),
        b"owned"
    );
    assert_eq!(std::fs::read(path).unwrap(), b"interrupted private upload");
}

#[tokio::test]
async fn replacing_content_keeps_identity_updates_fingerprint_and_feeds_the_next_seed() {
    let (_directory, mut runtime, owner, other) = fixture().await;
    runtime.config.asset_max_bytes = Some(4);
    let asset = runtime
        .upload_file_asset(&owner, upload("config"), vec![1, 2])
        .await
        .unwrap();
    let vm = runtime.define(&owner, attached(&asset.id)).await.unwrap();
    let replace = |filename: Option<&str>| FileAssetReplace {
        filename: filename.map(str::to_owned),
    };
    assert!(
        runtime
            .replace_file_asset(&other, &asset.id, replace(None), vec![9])
            .await
            .is_err()
    );
    assert!(
        runtime
            .replace_file_asset(&owner, &asset.id, replace(None), vec![0; 5])
            .await
            .is_err()
    );
    assert!(
        runtime
            .replace_file_asset(&owner, &asset.id, replace(Some("../x")), vec![9])
            .await
            .is_err()
    );
    assert_eq!(
        runtime.file_asset_content(&owner, &asset.id).await.unwrap(),
        [1, 2]
    );
    let replaced = runtime
        .replace_file_asset(&owner, &asset.id, replace(Some("v2.json")), vec![7, 8, 9])
        .await
        .unwrap();
    assert_eq!((&replaced.id, &replaced.alias), (&asset.id, &asset.alias));
    assert_eq!(replaced.filename, "v2.json");
    assert_eq!(replaced.size_bytes, 3);
    assert_ne!(replaced.sha256, asset.sha256);
    assert!(replaced.updated_at >= asset.updated_at);
    assert_eq!(replaced.vm_count, 1);
    assert_eq!(
        runtime.file_asset_content(&owner, &asset.id).await.unwrap(),
        [7, 8, 9]
    );
    // The next preparation reads the catalog, so a rebuilt seed carries the new bytes.
    let files = runtime.seed_files(&owner, &vm.spec).await.unwrap();
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(&files[0].content)
            .unwrap(),
        [7, 8, 9]
    );
    let stray: Vec<_> = std::fs::read_dir(runtime.config.asset_dir())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".import-"))
        .collect();
    assert!(stray.is_empty(), "replacement left temporary files behind");
}

// A replace whose row update fails leaves the old bytes and digest paired, with no new file.
#[tokio::test]
async fn failed_replace_keeps_the_previous_content_usable() {
    use sea_orm::ConnectionTrait;
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("config"), vec![1, 2])
        .await
        .unwrap();
    runtime
        .db
        .execute_unprepared(
            "CREATE TRIGGER refuse_replace BEFORE UPDATE ON file_assets \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .await
        .unwrap();
    let replace = FileAssetReplace { filename: None };
    assert!(
        runtime
            .replace_file_asset(&owner, &asset.id, replace, vec![7, 8, 9])
            .await
            .is_err()
    );
    assert_eq!(
        runtime.file_asset_content(&owner, &asset.id).await.unwrap(),
        [1, 2]
    );
    let files = std::fs::read_dir(runtime.config.asset_dir())
        .unwrap()
        .count();
    assert_eq!(files, 1, "a failed replace left its bytes behind");
    runtime
        .db
        .execute_unprepared("DROP TRIGGER refuse_replace")
        .await
        .unwrap();
    let replace = FileAssetReplace { filename: None };
    runtime
        .replace_file_asset(&owner, &asset.id, replace, vec![7, 8, 9])
        .await
        .unwrap();
    let files = std::fs::read_dir(runtime.config.asset_dir())
        .unwrap()
        .count();
    assert_eq!(files, 1, "the replaced bytes stayed on disk");
}

#[tokio::test]
async fn import_over_matches_the_alias_and_skips_the_download_on_a_matching_pin() {
    let (_directory, runtime, owner, other) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("model"), vec![1, 2])
        .await
        .unwrap();
    let import = |alias: &str, sha256: &str| firemage_wire::FileAssetImport {
        auth: Default::default(),
        connection: Some(firemage_wire::OutboundConnection::direct()),
        alias: alias.into(),
        filename: "config.json".into(),
        url: "https://127.0.0.1/model.bin".into(),
        sha256: Some(sha256.into()),
    };
    assert!(
        runtime
            .replace_file_asset_from_url(&other, &asset.id, import("model", &asset.sha256))
            .await
            .is_err()
    );
    let mismatch = runtime
        .replace_file_asset_from_url(&owner, &asset.id, import("renamed", &asset.sha256))
        .await
        .unwrap_err();
    assert!(mismatch.to_string().contains("alias"), "{mismatch}");
    firemage_queries::set_resource_source(
        &runtime.db,
        firemage_wire::ResourceSourceKind::FileAsset,
        &asset.id,
        &owner,
        None,
        Some(&firemage_wire::RemoteResourceSource {
            auth: Default::default(),
            git: None,
            resolved_commit: None,
            url: import("model", &asset.sha256).url,
            sha256: Some(asset.sha256.clone()),
            connection: firemage_wire::OutboundConnection::direct(),
        }),
    )
    .await
    .unwrap();
    let asset = runtime.file_asset(&owner, &asset.id).await.unwrap();
    let same = runtime
        .replace_file_asset_from_url(&owner, &asset.id, import("model", &asset.sha256))
        .await
        .unwrap();
    assert_eq!(same, asset);
    let mut renamed = import("model", &asset.sha256);
    renamed.filename = "model-v2.bin".into();
    let failed = runtime
        .replace_file_asset_from_url(&owner, &asset.id, renamed)
        .await
        .unwrap_err();
    assert!(
        failed.to_string().contains("public destination"),
        "{failed}"
    );
    assert_eq!(runtime.file_asset(&owner, &asset.id).await.unwrap(), asset);
    // A different pin goes to the download, which the private URL cannot satisfy.
    let failed = runtime
        .replace_file_asset_from_url(&owner, &asset.id, import("model", &"0".repeat(64)))
        .await
        .unwrap_err();
    assert!(
        failed.to_string().contains("public destination"),
        "{failed}"
    );
    assert_eq!(runtime.file_asset(&owner, &asset.id).await.unwrap(), asset);
    assert_eq!(
        runtime.file_asset_content(&owner, &asset.id).await.unwrap(),
        [1, 2]
    );
}

/// New and renamed aliases follow the 0.23 rule; an alias stored before it keeps working.
#[tokio::test]
async fn a_legacy_alias_keeps_working_while_new_ones_follow_the_rule() {
    let (_directory, runtime, owner, _) = fixture().await;
    let error = runtime
        .upload_file_asset(&owner, upload("a_b"), vec![1])
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "asset alias must be 1-63 letters, digits or dashes, starting and ending with a letter or digit"
    );
    let asset = runtime
        .upload_file_asset(&owner, upload("config"), vec![1])
        .await
        .unwrap();
    firemage_queries::alias_file_asset(&runtime.db, &owner, &asset.id, "app.env")
        .await
        .unwrap();
    assert!(
        runtime
            .alias_file_asset(&owner, &asset.id, "a_b")
            .await
            .is_err()
    );
    runtime
        .alias_file_asset(&owner, &asset.id, "app.env")
        .await
        .unwrap();
    let replace = FileAssetReplace { filename: None };
    let replaced = runtime
        .replace_file_asset(&owner, &asset.id, replace, vec![2])
        .await
        .unwrap();
    assert_eq!(replaced.alias, "app.env");
    runtime
        .alias_file_asset(&owner, &asset.id, "app-env")
        .await
        .unwrap();
}

#[path = "tests/identity_tests.rs"]
mod identity_tests;

#[tokio::test]
async fn refresh_rejects_uploaded_assets_and_cancelled_wait_does_not_block_on_manual_fetch() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("refresh"), b"old".to_vec())
        .await
        .unwrap();
    assert!(runtime.refresh_file_asset(&owner, &asset.id).await.is_err());
    let _held = runtime
        .lock(&format!("asset-fetch:{owner}:{}", asset.id))
        .await;
    let cancel = tokio_util::sync::CancellationToken::new();
    cancel.cancel();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        runtime.refresh_asset_source(&owner, &asset.id, None, Some(cancel)),
    )
    .await
    .unwrap();
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    assert_eq!(
        runtime.file_asset_content(&owner, &asset.id).await.unwrap(),
        b"old"
    );
}

#[path = "tests/refresh_tests.rs"]
mod refresh_tests;

#[path = "tests/trust_tests.rs"]
mod trust_tests;

#[path = "tests/import_trust_tests.rs"]
mod import_trust_tests;

#[path = "tests/git_import_tests.rs"]
mod git_import_tests;

#[path = "tests/deletion_tests.rs"]
mod deletion_tests;
