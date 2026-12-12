use crate::Runtime;
use base64::Engine;
use firemage_wire::{FileAssetReplace, FileAssetUpload, VmSpec, VmState};
use serde_json::json;

pub(in super::super) async fn fixture() -> (tempfile::TempDir, Runtime, String, String) {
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

pub(in super::super) fn upload(alias: &str) -> FileAssetUpload {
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
        .assets()
        .upload_file_asset(&owner, upload("config"), vec![1, 2])
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .upload_file_asset(&owner, upload("config"), vec![])
            .await
            .is_err()
    );
    runtime
        .assets()
        .upload_file_asset(&other, upload("config"), vec![])
        .await
        .unwrap();
    assert_eq!(runtime.assets().file_assets(&owner).await.unwrap().len(), 1);
    assert!(
        runtime
            .assets()
            .file_asset_content(&other, &asset.id)
            .await
            .is_err()
    );
    assert!(
        runtime
            .assets()
            .alias_file_asset(&other, &asset.id, "stolen")
            .await
            .is_err()
    );
    assert!(
        runtime
            .assets()
            .delete_file_asset(&other, &asset.id)
            .await
            .is_err()
    );
    assert!(runtime.define(&other, attached(&asset.id)).await.is_err());

    let vm = runtime.define(&owner, attached(&asset.id)).await.unwrap();
    assert_eq!(vm.state, VmState::Defined);
    let renamed = runtime
        .assets()
        .alias_file_asset(&owner, &asset.id, "review-config")
        .await
        .unwrap();
    assert_eq!(renamed.id, asset.id);
    assert_eq!(renamed.vm_count, 1);
    assert!(
        runtime
            .assets()
            .delete_file_asset(&owner, &asset.id)
            .await
            .is_err()
    );
    let mut spec = vm.spec;
    spec.attachments.clear();
    runtime.update(&owner, &vm.id, spec).await.unwrap();
    runtime
        .assets()
        .delete_file_asset(&owner, &asset.id)
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .file_assets(&owner)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!runtime.config.asset_dir().join(&asset.id).exists());
}

#[tokio::test]
async fn seed_preserves_binary_content_destination_and_permissions_and_rejects_tampering() {
    let (_directory, runtime, owner, other) = fixture().await;
    let bytes = vec![0, 255, 128, b'\n'];
    let asset = runtime
        .assets()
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
        .assets()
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
        .assets()
        .upload_file_asset(&owner, upload("config"), vec![])
        .await
        .unwrap();
    let assets = runtime.assets();
    let (created, deleted) = tokio::join!(
        runtime.define(&owner, attached(&asset.id)),
        assets.delete_file_asset(&owner, &asset.id)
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
        .assets()
        .upload_file_asset(&owner, upload("boundary"), vec![1, 2, 3, 4])
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .upload_file_asset(&owner, upload("too-large"), vec![0; 5])
            .await
            .is_err()
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        [1, 2, 3, 4]
    );
    let mut spec = attached(&asset.id);
    spec.userdata = Some("echo ready".into());
    assert_eq!(runtime.seed_files(&owner, &spec).await.unwrap().len(), 1);
    std::fs::write(runtime.config.asset_dir().join(&asset.id), [0; 5]).unwrap();
    assert!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .is_err()
    );
    assert!(
        runtime
            .assets()
            .validate_asset_attachments(&owner, &spec)
            .await
            .is_err()
    );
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
            .assets()
            .refresh_file_assets(&reader.id)
            .await
            .unwrap()
            .is_empty()
    );
    let rows = runtime.assets().refresh_file_assets(&owner).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].alias, "manual-txt");
    assert!(
        runtime
            .assets()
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
    assert!(
        runtime
            .assets()
            .import_file_asset(&owner, input)
            .await
            .is_err()
    );
    assert_eq!(
        runtime.assets().refresh_file_assets(&owner).await.unwrap(),
        rows
    );
}

#[tokio::test]
async fn replacing_content_keeps_identity_updates_fingerprint_and_feeds_the_next_seed() {
    let (_directory, mut runtime, owner, other) = fixture().await;
    runtime.config.asset_max_bytes = Some(4);
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("config"), vec![1, 2])
        .await
        .unwrap();
    let vm = runtime.define(&owner, attached(&asset.id)).await.unwrap();
    let replace = |filename: Option<&str>| FileAssetReplace {
        filename: filename.map(str::to_owned),
    };
    assert!(
        runtime
            .assets()
            .replace_file_asset(&other, &asset.id, replace(None), vec![9])
            .await
            .is_err()
    );
    assert!(
        runtime
            .assets()
            .replace_file_asset(&owner, &asset.id, replace(None), vec![0; 5])
            .await
            .is_err()
    );
    assert!(
        runtime
            .assets()
            .replace_file_asset(&owner, &asset.id, replace(Some("../x")), vec![9])
            .await
            .is_err()
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        [1, 2]
    );
    let replaced = runtime
        .assets()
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
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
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
async fn import_over_matches_the_alias_and_skips_the_download_on_a_matching_pin() {
    let (_directory, runtime, owner, other) = fixture().await;
    let asset = runtime
        .assets()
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
            .assets()
            .replace_file_asset_from_url(&other, &asset.id, import("model", &asset.sha256))
            .await
            .is_err()
    );
    let mismatch = runtime
        .assets()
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
    let asset = runtime
        .assets()
        .file_asset(&owner, &asset.id)
        .await
        .unwrap();
    let same = runtime
        .assets()
        .replace_file_asset_from_url(&owner, &asset.id, import("model", &asset.sha256))
        .await
        .unwrap();
    assert_eq!(same, asset);
    let mut renamed = import("model", &asset.sha256);
    renamed.filename = "model-v2.bin".into();
    let failed = runtime
        .assets()
        .replace_file_asset_from_url(&owner, &asset.id, renamed)
        .await
        .unwrap_err();
    assert!(
        failed.to_string().contains("public destination"),
        "{failed}"
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset(&owner, &asset.id)
            .await
            .unwrap(),
        asset
    );
    // A different pin goes to the download, which the private URL cannot satisfy.
    let failed = runtime
        .assets()
        .replace_file_asset_from_url(&owner, &asset.id, import("model", &"0".repeat(64)))
        .await
        .unwrap_err();
    assert!(
        failed.to_string().contains("public destination"),
        "{failed}"
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset(&owner, &asset.id)
            .await
            .unwrap(),
        asset
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        [1, 2]
    );
}

/// New and renamed aliases follow the 0.23 rule; an alias stored before it keeps working.
mod refresh;

mod trust;

mod import_trust;

mod git_import;

mod source_removal;

mod userdata;
