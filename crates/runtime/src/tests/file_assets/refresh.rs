use super::{fixture, upload};
use firemage_wire::{AssetSourceAuth, RemoteResourceSource, ResourceSourceKind};

#[tokio::test]
async fn source_auth_references_block_secret_deletion_and_are_owner_scoped() {
    let (_directory, runtime, owner, other) = fixture().await;
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "asset-token", "secret-value")
        .await
        .unwrap();
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("authenticated"), b"cache".to_vec())
        .await
        .unwrap();
    let source = RemoteResourceSource {
        url: "https://example.test/file?private=value".into(),
        sha256: None,
        connection: firemage_wire::OutboundConnection::direct(),
        auth: AssetSourceAuth {
            headers: std::collections::BTreeMap::from([(
                "authorization".into(),
                firemage_wire::AssetHeaderValue {
                    secret: "asset-token".into(),
                    prefix: "Bearer ".into(),
                },
            )]),
            ..Default::default()
        },
        git: None,
        resolved_commit: None,
    };
    firemage_queries::replace_resource_source(
        &runtime.db,
        ResourceSourceKind::FileAsset,
        &asset.id,
        &owner,
        None,
        Some(&source),
        None,
    )
    .await
    .unwrap();
    assert!(
        runtime
            .secrets()
            .await
            .unwrap()
            .delete(&owner, "asset-token")
            .await
            .is_err()
    );
    assert!(
        runtime
            .resource_source_view(&other, ResourceSourceKind::FileAsset, &asset.id)
            .await
            .is_err()
    );
    let view = runtime
        .resource_source_view(&owner, ResourceSourceKind::FileAsset, &asset.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.auth, source.auth);
    assert!(!view.url.contains("private=value"));
    assert_eq!(
        runtime
            .assets()
            .file_asset(&owner, &asset.id)
            .await
            .unwrap()
            .source_kind,
        firemage_wire::AssetSourceKind::Url
    );
}

use crate::catalog_transfer_fixture as transfer_fixture;

#[test]
fn authenticated_refresh_retains_source_and_rechecks_revocation() {
    const CHILD: &str = "FIREMAGE_ASSET_REFRESH_TEST_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(refresh_checks(std::path::Path::new(&path)));
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    std::fs::write(directory.path().join("cert.pem"), cert.cert.pem()).unwrap();
    std::fs::write(
        directory.path().join("key.pem"),
        cert.key_pair.serialize_pem(),
    )
    .unwrap();
    let output=std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","tests::file_assets::refresh::authenticated_refresh_retains_source_and_rechecks_revocation","--nocapture"])
        .env(CHILD,directory.path()).env("SSL_CERT_FILE",directory.path().join("cert.pem")).env_remove("SSL_CERT_DIR").output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}
async fn refresh_checks(path: &std::path::Path) {
    use sha2::{Digest, Sha256};
    let mut server = transfer_fixture::Server::new(path).await;
    let (_directory, mut runtime, owner, _) = fixture().await;
    runtime.config.outbound_private_hosts = Some(vec!["127.0.0.1".into()]);
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "asset-token", "first-value")
        .await
        .unwrap();
    let auth:AssetSourceAuth=serde_json::from_value(serde_json::json!({"headers":{"authorization":{"secret":"asset-token","prefix":"Bearer "}}})).unwrap();
    let proxy = runtime
        .create_upstream_proxy(
            &owner,
            serde_json::from_value(serde_json::json!({
                "alias": "asset-proxy", "proxy": {"url": server.proxy, "dns": "server"}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let input = firemage_wire::FileAssetImport {
        alias: "remote".into(),
        filename: "remote.txt".into(),
        url: format!("{}?signed=retained", server.url),
        sha256: Some(hex::encode(Sha256::digest(b"krn"))),
        connection: Some(firemage_wire::OutboundConnection {
            route: firemage_wire::OutboundRoute::Proxy { proxy: proxy.id },
            dns: None,
        }),
        auth: auth.clone(),
    };
    let fetch = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let input = input.clone();
        tokio::spawn(async move { runtime.assets().import_file_asset(&owner, input).await })
    };
    server.wait().await.send(()).unwrap();
    let asset = fetch.await.unwrap().unwrap();
    let refresh = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let id = asset.id.clone();
        tokio::spawn(async move { runtime.assets().refresh_file_asset(&owner, &id).await })
    };
    server.wait().await.send(()).unwrap();
    refresh.await.unwrap().unwrap();
    let row =
        firemage_queries::resource_source(&runtime.db, ResourceSourceKind::FileAsset, &asset.id)
            .await
            .unwrap()
            .unwrap();
    let update = firemage_wire::FileAssetSourceUpdate {
        revision: row.revision as u64,
        url: None,
        sha256: None,
        connection: firemage_wire::OutboundConnection::direct(),
        auth,
        git: None,
        reset_host_key: false,
    };
    let edit = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let id = asset.id.clone();
        let update = update.clone();
        tokio::spawn(async move {
            runtime
                .assets()
                .update_file_asset_source(&owner, &id, update)
                .await
        })
    };
    server.wait().await.send(()).unwrap();
    edit.await.unwrap().unwrap();
    let current =
        firemage_queries::resource_source(&runtime.db, ResourceSourceKind::FileAsset, &asset.id)
            .await
            .unwrap()
            .unwrap();
    let source: RemoteResourceSource = serde_json::from_str(&current.source).unwrap();
    assert_eq!(source.url, input.url);
    assert!(source.sha256.is_none());
    assert!(
        runtime
            .assets()
            .update_file_asset_source(&owner, &asset.id, update)
            .await
            .unwrap_err()
            .is::<firemage_queries::CatalogRevisionConflict>()
    );
    assert!(server.arrived.try_recv().is_err());
    let refresh = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let id = asset.id.clone();
        tokio::spawn(async move { runtime.assets().refresh_file_asset(&owner, &id).await })
    };
    let release = server.wait().await;
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "asset-token", "rotated")
        .await
        .unwrap();
    release.send(()).unwrap();
    assert!(refresh.await.unwrap().is_err());
    assert_eq!(
        firemage_queries::resource_source(&runtime.db, ResourceSourceKind::FileAsset, &asset.id)
            .await
            .unwrap()
            .unwrap(),
        current
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        b"krn"
    );
    lifecycle_refresh(&runtime, &owner, &asset.id, &mut server).await;
}
async fn lifecycle_refresh(
    runtime: &crate::Runtime,
    owner: &str,
    asset: &str,
    server: &mut transfer_fixture::Server,
) {
    let mut runtime = runtime.clone();
    runtime.config.allow_trusted_vms = Some(true);
    runtime.config.firecracker = Some(firemage_test_support::binary());
    runtime.config.firecracker_args = Some(vec!["vmm-seed".into()]);
    std::fs::create_dir_all(runtime.config.kernel_dir()).unwrap();
    std::fs::write(runtime.config.kernel_dir().join("kernel"), b"kernel").unwrap();
    let spec=serde_json::from_value(serde_json::json!({"name":"refresh-start","security":{"mode":"trusted"},"kernel":{"kind":"kernel","name":"kernel"},
        "attachments":[{"asset_id":asset,"destination":"/workspace/input","refresh":"on_start"}]})).unwrap();
    let vm = runtime.define(owner, spec).await.unwrap();
    std::fs::create_dir_all(runtime.directory(&vm.id)).unwrap();
    std::fs::write(
        runtime.directory(&vm.id).join("rootfs.ext4"),
        b"retained-disk",
    )
    .unwrap();
    assert!(server.arrived.try_recv().is_err());
    runtime.launch_plan(owner, &vm.id).await.unwrap();
    assert!(server.arrived.try_recv().is_err());
    let prepare = {
        let runtime = runtime.clone();
        let owner = owner.to_owned();
        let id = vm.id.clone();
        tokio::spawn(async move {
            runtime
                .action(&owner, &id, firemage_wire::VmAction::Prepare)
                .await
        })
    };
    server.wait().await.send(()).unwrap();
    prepare.await.unwrap().unwrap();
    let prepared = firemage_queries::vm(&runtime.db, owner, &vm.id)
        .await
        .unwrap();
    use std::os::unix::fs::MetadataExt;
    let prepared_seed = std::fs::metadata(runtime.directory(&vm.id).join("seed.ext4"))
        .unwrap()
        .ino();
    // Keep the prepared VMM's open inode alive while Start replaces the named seed.
    std::fs::rename(
        runtime.directory(&vm.id).join("seed.ext4"),
        runtime.directory(&vm.id).join("prepared-seed.ext4"),
    )
    .unwrap();
    let start = {
        let runtime = runtime.clone();
        let owner = owner.to_owned();
        let id = vm.id.clone();
        tokio::spawn(async move {
            runtime
                .action(&owner, &id, firemage_wire::VmAction::start())
                .await
        })
    };
    server.wait().await.send(()).unwrap();
    start.await.unwrap().unwrap();
    let started = firemage_queries::vm(&runtime.db, owner, &vm.id)
        .await
        .unwrap();
    assert_ne!(
        prepared.pid, started.pid,
        "ready refresh must reopen seed through a new VMM"
    );
    let trace: serde_json::Value =
        serde_json::from_slice(&std::fs::read(format!("{}.seed.json", started.socket)).unwrap())
            .unwrap();
    let seed = runtime.directory(&vm.id).join("seed.ext4");
    assert_ne!(prepared_seed, std::fs::metadata(&seed).unwrap().ino());
    assert_eq!(
        trace["inode"].as_u64().unwrap(),
        std::fs::metadata(&seed).unwrap().ino()
    );
    use sha2::Digest;
    assert_eq!(
        trace["sha256"].as_str().unwrap(),
        hex::encode(sha2::Sha256::digest(std::fs::read(seed).unwrap()))
    );
    assert_eq!(
        std::fs::read(runtime.directory(&vm.id).join("rootfs.ext4")).unwrap(),
        b"retained-disk"
    );
    runtime
        .action(owner, &vm.id, firemage_wire::VmAction::Stop)
        .await
        .unwrap();
    let stopped = {
        let runtime = runtime.clone();
        let owner = owner.to_owned();
        let id = vm.id.clone();
        tokio::spawn(async move {
            runtime
                .action(&owner, &id, firemage_wire::VmAction::start())
                .await
        })
    };
    let release = server.wait().await;
    let stop = {
        let runtime = runtime.clone();
        let owner = owner.to_owned();
        let id = vm.id.clone();
        tokio::spawn(async move {
            runtime
                .action(&owner, &id, firemage_wire::VmAction::Stop)
                .await
        })
    };
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(8), stopped)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    drop(release);
    tokio::time::timeout(std::time::Duration::from_secs(8), stop)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let final_state = firemage_queries::vm(&runtime.db, owner, &vm.id)
        .await
        .unwrap();
    assert_eq!(final_state.state, "stopped");
    assert!(final_state.pid.is_none());
}
