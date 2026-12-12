use firemage_wire::{KernelImport, OutboundConnection, OutboundRoute, ResourceSourceKind};
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serde_json::json;

use crate::catalog_transfer_fixture as fixture;

#[test]
fn kernel_reimports_recheck_authority_during_transfer() {
    const CHILD: &str = "FIREMAGE_KERNEL_IMPORT_TEST_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(check(std::path::Path::new(&path)));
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
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "kernel_import::tests::kernel_reimports_recheck_authority_during_transfer",
            "--nocapture",
        ])
        .env(CHILD, directory.path())
        .env("SSL_CERT_FILE", directory.path().join("cert.pem"))
        .env_remove("SSL_CERT_DIR")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}

fn begin(
    runtime: &crate::Runtime,
    owner: &str,
    input: &KernelImport,
) -> tokio::task::JoinHandle<anyhow::Result<firemage_wire::Kernel>> {
    let runtime = runtime.clone();
    let owner = owner.to_owned();
    let input = input.clone();
    tokio::spawn(async move { runtime.import_kernel(&owner, &input).await })
}
async fn proxy(
    runtime: &crate::Runtime,
    owner: &str,
    alias: &str,
    url: &str,
) -> firemage_orm::upstream_proxies::Model {
    runtime
        .create_upstream_proxy(
            owner,
            serde_json::from_value(json!({
                "alias":alias, "proxy":{"url":url,"dns":"server"}
            }))
            .unwrap(),
        )
        .await
        .unwrap()
}
fn connection(id: &str) -> Option<OutboundConnection> {
    Some(OutboundConnection {
        route: OutboundRoute::Proxy { proxy: id.into() },
        dns: None,
    })
}
async fn source(runtime: &crate::Runtime) -> firemage_orm::resource_sources::Model {
    firemage_queries::resource_source(&runtime.db, ResourceSourceKind::Kernel, "shared-kernel")
        .await
        .unwrap()
        .unwrap()
}
async fn check(path: &std::path::Path) {
    let mut server = fixture::Server::new(path).await;
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let first = firemage_queries::add_user(&db, "first-admin".into(), None, true, None)
        .await
        .unwrap();
    let second = firemage_queries::add_user(&db, "second-admin".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(path.join("data")),
            kernel_dir: Some(path.join("kernels")),
            outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
            ..Default::default()
        },
    );
    let first_proxy = proxy(&runtime, &first.id, "first-proxy", &server.proxy).await;
    let second_proxy = proxy(&runtime, &second.id, "second-proxy", &server.proxy).await;
    let mut input = KernelImport {
        name: "shared-kernel".into(),
        alias: "shared".into(),
        url: server.url.clone(),
        sha256: String::new(),
        reimport: false,
        connection: connection(&first_proxy.id),
    };
    let task = begin(&runtime, &first.id, &input);
    server.wait().await.send(()).unwrap();
    task.await.unwrap().unwrap();
    input.reimport = true;
    // A reimport replaces changed bytes under the same name and alias; a retry is a no-op.
    let catalog = firemage_kernels::Catalog::open(&runtime.config.kernel_dir()).unwrap();
    let mut older = catalog.temporary().unwrap();
    std::io::Write::write_all(older.as_file_mut(), b"older").unwrap();
    catalog.replace(&input.name, older).unwrap();
    for _ in 0..2 {
        let task = begin(&runtime, &first.id, &input);
        server.wait().await.send(()).unwrap();
        let kernel = task.await.unwrap().unwrap();
        assert_eq!(kernel.alias.as_deref(), Some("shared"));
        assert_eq!(kernel.size_bytes, 3);
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut firemage_kernels::Catalog::open(&runtime.config.kernel_dir())
                .unwrap()
                .file(&input.name)
                .unwrap(),
            &mut bytes,
        )
        .unwrap();
        assert_eq!(bytes, b"krn");
    }
    assert!(
        runtime.import_kernel(&second.id, &input).await.is_err(),
        "another administrator cannot borrow the importing owner's route"
    );
    assert!(server.arrived.try_recv().is_err());
    input.connection = connection(&second_proxy.id);
    let task = begin(&runtime, &second.id, &input);
    server.wait().await.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(source(&runtime).await.owner_id, second.id);
    runtime
        .delete_upstream_proxy(&first.id, &first_proxy.id)
        .await
        .unwrap();
    let original = source(&runtime).await;

    let task = begin(&runtime, &second.id, &input);
    let release = server.wait().await;
    let mut disabled = second.clone().into_active_model();
    disabled.disabled = Set(true);
    disabled.update(&runtime.db).await.unwrap();
    release.send(()).unwrap();
    assert!(task.await.unwrap().is_err());
    assert_eq!(source(&runtime).await, original);
    assert!(runtime.import_kernel(&second.id, &input).await.is_err());
    assert!(server.arrived.try_recv().is_err());
    let mut enabled = second.clone().into_active_model();
    enabled.disabled = Set(false);
    enabled.update(&runtime.db).await.unwrap();

    let task = begin(&runtime, &second.id, &input);
    let release = server.wait().await;
    runtime.update_upstream_proxy(&second.id, &second_proxy.id, serde_json::from_value(json!({
        "revision":second_proxy.revision,"alias":"edited-route","proxy":{"url":server.proxy,"dns":"server"}
    })).unwrap()).await.unwrap();
    release.send(()).unwrap();
    assert!(task.await.unwrap().is_err());
    assert_eq!(source(&runtime).await, original);

    let transient = proxy(&runtime, &second.id, "transient", &server.proxy).await;
    let mut pending = input.clone();
    pending.connection = connection(&transient.id);
    let task = begin(&runtime, &second.id, &pending);
    let release = server.wait().await;
    runtime
        .delete_upstream_proxy(&second.id, &transient.id)
        .await
        .unwrap();
    release.send(()).unwrap();
    assert!(task.await.unwrap().is_err());
    assert_eq!(source(&runtime).await, original);

    let old = begin(&runtime, &second.id, &input);
    let release = server.wait().await;
    let mut concurrent = input.clone();
    concurrent.alias = "current-alias".into();
    let current = begin(&runtime, &second.id, &concurrent);
    server.wait().await.send(()).unwrap();
    current.await.unwrap().unwrap();
    let current_source = source(&runtime).await;
    release.send(()).unwrap();
    assert!(old.await.unwrap().is_err());
    assert_eq!(source(&runtime).await, current_source);
    assert_eq!(
        runtime.kernel(&input.name).await.unwrap().alias.as_deref(),
        Some("current-alias")
    );
    let mut bytes = Vec::new();
    use std::io::Read;
    firemage_kernels::Catalog::open(&runtime.config.kernel_dir())
        .unwrap()
        .file(&input.name)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, b"krn");

    let task = begin(&runtime, &second.id, &input);
    let release = server.wait().await;
    runtime.delete_kernel(&input.name).await.unwrap();
    release.send(()).unwrap();
    assert!(task.await.unwrap().is_err());
    assert!(runtime.kernel(&input.name).await.is_err());
    assert!(
        firemage_queries::resource_source(&runtime.db, ResourceSourceKind::Kernel, &input.name)
            .await
            .unwrap()
            .is_none()
    );
}
