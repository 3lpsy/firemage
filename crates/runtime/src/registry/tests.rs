use firemage_wire::VmSpec;
use serde_json::json;

fn spec() -> VmSpec {
    serde_json::from_value(json!({"name":"private-image","rootfs":{
        "kind":"oci", "connection":{"route":{"mode":"direct"}}, "image":format!("registry.example/team/image@sha256:{}", "a".repeat(64)),
        "registry":{"auth":{"kind":"basic","username":"robot","password_secret":"registry-password"},"ca_secret":"registry-ca"}
    }})).unwrap()
}

#[tokio::test]
async fn registry_secrets_are_owner_scoped_and_rechecked_before_edit_and_prepare() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let other = firemage_queries::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().to_owned()),
            ..Default::default()
        },
    );
    let password = "must-never-appear-in-vm-or-error";
    let vault = runtime.secrets().await.unwrap();
    vault
        .put(&owner.id, "registry-password", password)
        .await
        .unwrap();
    let ca = runtime.egress().await.unwrap().ca_certificate_pem();
    vault.put(&owner.id, "registry-ca", &ca).await.unwrap();
    let denied = runtime.define(&other.id, spec()).await.unwrap_err();
    assert!(
        denied
            .to_string()
            .contains("registry secret is unavailable")
    );
    assert!(!format!("{denied:#}").contains(password));
    let vm = runtime.define(&owner.id, spec()).await.unwrap();
    assert!(!serde_json::to_string(&vm).unwrap().contains(password));
    let row = firemage_queries::vm(&runtime.db, &owner.id, &vm.id)
        .await
        .unwrap();
    assert!(!row.spec.contains(password));
    let error = vault
        .delete(&owner.id, "registry-password")
        .await
        .unwrap_err();
    assert!(error.is::<firemage_queries::CatalogInUse>());
    let mut detached = spec();
    let Some(firemage_wire::Asset::Oci { registry, .. }) = &mut detached.rootfs else {
        panic!("expected an OCI test asset");
    };
    *registry = None;
    runtime.update(&owner.id, &vm.id, detached).await.unwrap();
    vault.delete(&owner.id, "registry-password").await.unwrap();
    let error = runtime.update(&owner.id, &vm.id, spec()).await.unwrap_err();
    assert!(error.to_string().contains("registry secret is unavailable"));
    let error = runtime.materialize_assets(&row, &spec()).await.unwrap_err();
    assert!(error.to_string().contains("registry secret is unavailable"));
    assert!(!format!("{error:#}").contains(password));
}

#[tokio::test]
async fn registry_bearer_header_validation_does_not_echo_token() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let token = "private-token\r\nInjected: value";
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&user.id, "token", token)
        .await
        .unwrap();
    let access =
        serde_json::from_value(json!({"auth":{"kind":"bearer","token_secret":"token"}})).unwrap();
    let result = runtime
        .registry_options(
            &user.id,
            Some(&access),
            Some(&firemage_wire::OutboundConnection::direct()),
        )
        .await;
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("invalid token accepted"),
    };
    assert!(!format!("{error:#}").contains(token));
}

// Disk and registry downloads refuse private literal hosts unless allowlisted or proxied.
#[tokio::test]
async fn downloads_refuse_private_literal_hosts_without_opt_in() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let runtime = |config: firemage_config::Server| crate::Runtime::new(db.clone(), config);
    let asset = |value: serde_json::Value| -> firemage_wire::Asset {
        serde_json::from_value(value).unwrap()
    };
    let digest = "a".repeat(64);
    let private = [
        asset(json!({"kind":"remote","url":"https://169.254.169.254/disk","sha256":digest})),
        asset(json!({"kind":"remote","url":"https://[::1]:8443/disk","sha256":digest})),
        asset(json!({"kind":"oci","image":"127.0.0.1:5000/team/app:1"})),
        asset(json!({"kind":"oci","image":"10.0.0.5/app:1"})),
    ];
    let public = [
        asset(json!({"kind":"remote","url":"https://example.com/disk","sha256":digest})),
        asset(json!({"kind":"oci","image":"alpine:3"})),
        asset(json!({"kind":"oci","image":"registry.example/team/app:1"})),
    ];
    let strict = runtime(Default::default());
    for item in &private {
        assert!(strict.ensure_download_host(item).is_err(), "{item:?}");
    }
    for item in &public {
        strict.ensure_download_host(item).unwrap();
    }
    let allowed = runtime(firemage_config::Server {
        outbound_private_hosts: Some(vec!["10.0.0.5".into()]),
        ..Default::default()
    });
    allowed.ensure_download_host(&private[3]).unwrap();
    assert!(allowed.ensure_download_host(&private[0]).is_err());
}

mod vault;
