use super::{fixture, upload};
use firemage_wire::{FileAssetReplace, VmConfigImport, VmSpec};
use serde_json::json;

fn userdata(id: &str) -> VmSpec {
    serde_json::from_value(json!({"name": "agent", "userdata_asset": id})).unwrap()
}

#[tokio::test]
async fn userdata_asset_feeds_the_seed_blocks_deletion_and_follows_replacements() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("init"), b"#!/bin/sh\necho one\n".to_vec())
        .await
        .unwrap();
    let vm = runtime.define(&owner, userdata(&asset.id)).await.unwrap();
    let (_, script) = runtime
        .seed_files_with_network(&owner, &vm.spec, None, &Default::default())
        .await
        .unwrap();
    assert_eq!(script.as_deref(), Some("#!/bin/sh\necho one\n"));
    let replace = FileAssetReplace::default();
    runtime
        .assets()
        .replace_file_asset(&owner, &asset.id, replace, b"echo two\n".to_vec())
        .await
        .unwrap();
    let (_, script) = runtime
        .seed_files_with_network(&owner, &vm.spec, None, &Default::default())
        .await
        .unwrap();
    assert_eq!(script.as_deref(), Some("echo two\n"));
    assert_eq!(
        runtime
            .assets()
            .file_asset(&owner, &asset.id)
            .await
            .unwrap()
            .vm_count,
        1
    );
    let error = runtime.assets().delete_file_asset(&owner, &asset.id).await;
    assert!(error.unwrap_err().to_string().contains("or userdata"));
    let rows = runtime.attachments(&owner, &vm.id).await.unwrap();
    assert_eq!(
        (rows[0].kind.as_str(), rows[0].name.as_str(), rows[0].mode),
        ("Userdata", "init", 0o600)
    );
}

#[tokio::test]
async fn binary_oversized_and_foreign_userdata_assets_are_refused() {
    let (_directory, runtime, owner, other) = fixture().await;
    let binary = runtime
        .assets()
        .upload_file_asset(&owner, upload("blob"), vec![b'#', 0, 0xff])
        .await
        .unwrap();
    let error = runtime.define(&owner, userdata(&binary.id)).await;
    assert!(format!("{:#}", error.unwrap_err()).contains("UTF-8 text"));
    let large = runtime
        .assets()
        .upload_file_asset(&owner, upload("large"), vec![b'#'; 4 * 1024 * 1024 + 1])
        .await
        .unwrap();
    let error = runtime.define(&owner, userdata(&large.id)).await;
    assert!(error.unwrap_err().to_string().contains("exceeds 4 MiB"));
    let foreign = runtime
        .assets()
        .upload_file_asset(&other, upload("init"), b"echo\n".to_vec())
        .await
        .unwrap();
    let error = runtime.define(&owner, userdata(&foreign.id)).await;
    assert!(error.unwrap_err().is::<firemage_queries::NotFound>());

    let script = runtime
        .assets()
        .upload_file_asset(&owner, upload("init"), b"echo\n".to_vec())
        .await
        .unwrap();
    let vm = runtime.define(&owner, userdata(&script.id)).await.unwrap();
    let replace = FileAssetReplace::default();
    let error = runtime
        .assets()
        .replace_file_asset(&owner, &script.id, replace, vec![0xff])
        .await;
    assert!(
        error
            .unwrap_err()
            .to_string()
            .contains("userdata of VM agent")
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &script.id)
            .await
            .unwrap(),
        b"echo\n"
    );
    let mut spec = vm.spec;
    spec.userdata_asset = Some(binary.id);
    assert!(runtime.update(&owner, &vm.id, spec).await.is_err());
}

#[tokio::test]
async fn portable_documents_carry_the_userdata_alias() {
    let (_directory, runtime, owner, other) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("init"), b"echo\n".to_vec())
        .await
        .unwrap();
    let vm = runtime.define(&owner, userdata(&asset.id)).await.unwrap();
    let toml = runtime
        .export_vm_config(&owner, &vm.id, false)
        .await
        .unwrap();
    assert!(toml.contains("userdata_alias = \"init\""), "{toml}");
    assert!(!toml.contains(&asset.id), "{toml}");
    let input = VmConfigImport {
        toml,
        name: Some("copy".into()),
        keep_address: false,
        rebuild: false,
    };
    let (_, preview) = runtime
        .resolve_vm_config(&owner, &input, None)
        .await
        .unwrap();
    assert!(
        preview
            .references
            .iter()
            .any(|item| item.kind == "Userdata asset" && item.alias == "init")
    );
    let copy = runtime
        .import_vm_config(&owner, &input, None)
        .await
        .unwrap();
    assert_eq!(copy.spec.userdata_asset, Some(asset.id));
    assert!(
        runtime
            .import_vm_config(&other, &input, None)
            .await
            .is_err()
    );
}
