use super::{preflight, save_prepared};
use crate::App;
use firemage_config::{ConfigEdit, ManagedConfig, Server};

#[tokio::test]
async fn oidc_save_rejects_a_proxy_changed_after_preflight_without_writing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let input: firemage_wire::UpstreamProxyInput = serde_json::from_value(serde_json::json!({
        "alias":"oidc", "proxy":{"url":"http://proxy.example.test:3128", "dns":"server"}
    }))
    .unwrap();
    let proxy = firemage_queries::insert_upstream_proxy(&db, &owner.id, &input)
        .await
        .unwrap();
    std::fs::write(&path, "[server]\n").unwrap();
    let mut app = App::new(firemage_runtime::Runtime::new(
        db.clone(),
        Server {
            data_dir: Some(directory.path().join("data")),
            ..Default::default()
        },
    ))
    .unwrap();
    app.management = std::sync::Arc::new(ManagedConfig::new(
        Some(path.clone()),
        Server::default(),
        Server::default(),
    ));
    let before = app.management.view().unwrap();
    let edit = ConfigEdit {
        revision: before.revision,
        toml: format!(
            "[server]\n[server.oidc_outbound]\nowner='{}'\n[server.oidc_outbound.connection.route]\nmode='proxy'\nproxy='{}'\n",
            owner.id, proxy.id
        ),
        keep_host_managed: false,
    };
    let prepared = preflight(&app, &owner.id, &edit).await.unwrap();
    let update = firemage_wire::UpstreamProxyUpdate { revision: 1, input };
    let changed_id = proxy.id.clone();
    let changed_owner = owner.id.clone();
    tokio::spawn(async move {
        firemage_queries::update_upstream_proxy(&db, &changed_owner, &changed_id, &update)
            .await
            .unwrap();
    })
    .await
    .unwrap();
    let error = save_prepared(&app, edit.clone(), &prepared)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("changed during validation"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[server]\n");
    let prepared = preflight(&app, &owner.id, &edit).await.unwrap();
    let saved = save_prepared(&app, edit, &prepared).await.unwrap();
    assert!(saved.restart_required.contains(&"oidc_outbound".to_owned()));
    assert_eq!(app.management.snapshot().oidc_outbound, None);
    assert!(std::fs::read_to_string(path).unwrap().contains(&proxy.id));
}
