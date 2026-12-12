use serde_json::json;

/// Remote apply lists every new name that breaks the alias rule before its first upload;
/// a secret, network or service route the caller already holds keeps its older name.
#[tokio::test]
async fn remote_apply_refuses_new_legacy_names_before_uploading() {
    let root = tempfile::tempdir().unwrap();
    let flags = firemage_config::Server {
        data_dir: Some(root.path().join("data")),
        ..Default::default()
    };
    firemage_cli_support::direct::init(flags.clone(), false)
        .await
        .unwrap();
    let backend = firemage_cli_support::direct::open_readonly(flags)
        .await
        .unwrap();
    let direct = backend.direct().unwrap();
    let (db, owner) = (&direct.runtime().db, direct.owner.as_str());
    // Seed rows as 0.22 stored them; the create paths refuse these names now.
    firemage_queries::put_secret(db, owner, "OLD_TOKEN", "v1:00:00".into())
        .await
        .unwrap();
    let network = json!({"name": "ci_net", "subnet": "10.77.1.0/29", "gateway": "10.77.1.1",
        "policy": {"mode": "firemage-only"}});
    firemage_queries::insert_network(db, owner, "ci_net", network.to_string())
        .await
        .unwrap();
    let map = json!({"alias": "web_app", "enabled": true,
        "listener": {"mode": "tcp", "bind": {"address": "127.0.0.1", "port": 2200}},
        "routes": [{"name": "api_v1", "guest_port": 22}]});
    let create = serde_json::from_value(json!({"definition": map})).unwrap();
    firemage_queries::insert_service_map(db, owner, &create)
        .await
        .unwrap();
    let document = |secrets: serde_json::Value| {
        serde_json::from_value(json!({"version": 1, "secrets": secrets,
            "networks": [network], "service_maps": [map]}))
        .unwrap()
    };
    let check = super::super::apply::names::ensure_new_names;
    check(&backend, &document(json!(["OLD_TOKEN"])))
        .await
        .unwrap();
    let error = check(&backend, &document(json!(["OLD_TOKEN", "NEW_TOKEN"])))
        .await
        .unwrap_err();
    assert!(
        error.to_string().ends_with(r#"rename secret "NEW_TOKEN""#),
        "{error}"
    );
}
