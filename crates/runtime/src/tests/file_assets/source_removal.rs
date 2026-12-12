use super::{fixture, upload};
use firemage_wire::{
    AssetRefreshPolicy, FileAssetReplace, FileAssetTextUpdate, LineEndings, RemoteResourceSource,
    ResourceSourceKind, VmSpec,
};
use serde_json::json;

async fn remote(runtime: &crate::Runtime, owner: &str) -> firemage_wire::FileAsset {
    let asset = runtime
        .assets()
        .upload_file_asset(owner, upload("remote"), b"echo original\n".to_vec())
        .await
        .unwrap();
    let source = RemoteResourceSource {
        url: "https://example.test/script".into(),
        sha256: None,
        connection: firemage_wire::OutboundConnection::direct(),
        auth: Default::default(),
        git: None,
        resolved_commit: None,
    };
    firemage_queries::replace_resource_source(
        &runtime.db,
        ResourceSourceKind::FileAsset,
        &asset.id,
        owner,
        None,
        Some(&source),
        None,
    )
    .await
    .unwrap();
    asset
}

fn binding(id: &str, userdata: bool) -> VmSpec {
    serde_json::from_value(if userdata {
        json!({"name": "refresh-userdata", "userdata_asset": id,
            "userdata_asset_refresh": "on_start"})
    } else {
        json!({"name": "refresh-attachments", "attachments": [
            {"asset_id": id, "destination": "/workspace/cached"},
            {"asset_id": id, "destination": "/workspace/refreshed", "refresh": "on_start"}
        ]})
    })
    .unwrap()
}

#[tokio::test]
async fn binary_and_text_replacements_preserve_sources_required_by_any_binding() {
    for userdata in [false, true] {
        let (_directory, runtime, owner, other) = fixture().await;
        let asset = remote(&runtime, &owner).await;
        // An earlier cached-only VM must not hide a later binding requiring this source.
        let cached = serde_json::from_value(json!({"name": "cached", "attachments": [
            {"asset_id": asset.id, "destination": "/workspace/input"}
        ]}))
        .unwrap();
        runtime.define(&owner, cached).await.unwrap();
        let vm = runtime
            .define(&owner, binding(&asset.id, userdata))
            .await
            .unwrap();
        let before = firemage_queries::file_asset(&runtime.db, &owner, &asset.id)
            .await
            .unwrap();
        let source = firemage_queries::resource_source(
            &runtime.db,
            ResourceSourceKind::FileAsset,
            &asset.id,
        )
        .await
        .unwrap();
        let binary = runtime
            .assets()
            .replace_file_asset(
                &owner,
                &asset.id,
                FileAssetReplace::default(),
                b"echo replacement\n".to_vec(),
            )
            .await;
        let text = runtime
            .assets()
            .edit_file_asset_text(
                &owner,
                &asset.id,
                &asset.sha256,
                FileAssetTextUpdate {
                    content: "echo edited\n".into(),
                    line_endings: LineEndings::Lf,
                },
            )
            .await;
        for result in [binary, text] {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("required for refresh on start")
            );
        }
        assert!(
            runtime
                .assets()
                .replace_file_asset(
                    &other,
                    &asset.id,
                    FileAssetReplace::default(),
                    b"foreign".to_vec(),
                )
                .await
                .unwrap_err()
                .is::<firemage_queries::NotFound>()
        );
        assert_eq!(
            firemage_queries::file_asset(&runtime.db, &owner, &asset.id)
                .await
                .unwrap(),
            before
        );
        assert_eq!(
            firemage_queries::resource_source(
                &runtime.db,
                ResourceSourceKind::FileAsset,
                &asset.id,
            )
            .await
            .unwrap(),
            source
        );
        assert_eq!(
            runtime
                .assets()
                .file_asset_content(&owner, &asset.id)
                .await
                .unwrap(),
            b"echo original\n"
        );
        assert_eq!(
            std::fs::read_dir(runtime.config.asset_dir())
                .unwrap()
                .count(),
            1
        );

        let mut spec = vm.spec;
        spec.userdata_asset_refresh = AssetRefreshPolicy::Cached;
        for attachment in &mut spec.attachments {
            attachment.refresh = AssetRefreshPolicy::Cached;
        }
        runtime.update(&owner, &vm.id, spec).await.unwrap();
        let saved = runtime
            .assets()
            .replace_file_asset(
                &owner,
                &asset.id,
                FileAssetReplace::default(),
                b"echo replacement\n".to_vec(),
            )
            .await
            .unwrap();
        assert_eq!(saved.source_kind, firemage_wire::AssetSourceKind::Uploaded);
        assert!(
            firemage_queries::resource_source(
                &runtime.db,
                ResourceSourceKind::FileAsset,
                &asset.id,
            )
            .await
            .unwrap()
            .is_none()
        );
    }
}

#[tokio::test]
async fn source_removal_and_refresh_binding_creation_cannot_both_succeed() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = remote(&runtime, &owner).await;
    let assets = runtime.assets();
    let (created, replaced) = tokio::join!(
        runtime.define(&owner, binding(&asset.id, false)),
        assets.replace_file_asset(
            &owner,
            &asset.id,
            FileAssetReplace::default(),
            b"replacement".to_vec(),
        ),
    );
    assert_ne!(created.is_ok(), replaced.is_ok());
    assert_eq!(
        firemage_queries::resource_source(&runtime.db, ResourceSourceKind::FileAsset, &asset.id,)
            .await
            .unwrap()
            .is_some(),
        created.is_ok()
    );
}
