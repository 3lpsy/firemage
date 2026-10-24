use super::*;
use firemage_wire::{AppliedAction, CredentialBootstrapStep, ManifestDocument, SecretSource};
use serde_json::json;

fn document() -> ManifestDocument {
    serde_json::from_value(json!({
        "version": 1,
        "secrets": ["bootstrap", "proxy-password"],
        "secret_sources": {"proxy-password": {
            "provider": "vault", "engine": "v2", "mount": "secret",
            "path": "application", "field": "password"
        }},
        "credential_providers": [{"name": "vault", "source": {
            "kind": "vault-kv", "address": "https://127.0.0.1:1",
            "token_secret": "bootstrap", "connection": {"route": {"mode": "direct"}}
        }}],
        "upstream_proxies": [{"alias": "upstream", "proxy": {
            "url": "http://127.0.0.1:2", "username": "user",
            "password": {"secret": "proxy-password"}
        }}]
    }))
    .unwrap()
}

async fn fixture() -> (tempfile::TempDir, firemage_runtime::Runtime, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "bootstrap", "local-token")
        .await
        .unwrap();
    (dir, runtime, owner)
}

#[tokio::test]
async fn remote_sources_bootstrap_before_consumers_without_reading_remote_values() {
    let (_dir, runtime, owner) = fixture().await;
    let doc = document();
    assert_eq!(
        doc.credential_bootstrap().unwrap(),
        vec![
            CredentialBootstrapStep::Provider("vault".into()),
            CredentialBootstrapStep::SecretSource("proxy-password".into()),
            CredentialBootstrapStep::Proxy("upstream".into()),
        ]
    );
    let first = apply_credential_bootstrap(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(first.secret_sources[0].action, AppliedAction::Created);
    assert_eq!(first.upstream_proxies[0].action, AppliedAction::Created);
    let rows = runtime.secrets().await.unwrap().list(&owner).await.unwrap();
    let secret = rows
        .iter()
        .find(|row| row.name == "proxy-password")
        .unwrap();
    let SecretSource::VaultKv(source) = &secret.source else {
        panic!("missing Vault source")
    };
    assert_eq!(
        Some(&source.provider),
        first.credential_providers[0].id.as_ref()
    );
    let second = apply_credential_bootstrap(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(second.secret_sources[0].action, AppliedAction::Unchanged);
    assert_eq!(
        second.credential_providers[0].action,
        AppliedAction::Unchanged
    );
    assert_eq!(second.upstream_proxies[0].action, AppliedAction::Unchanged);
}

#[tokio::test]
async fn cycle_and_foreign_reference_preflight_leave_catalogs_empty() {
    let (_dir, runtime, owner) = fixture().await;
    let mut doc = document();
    let firemage_wire::ProviderSource::VaultKv(vault) = &mut doc.credential_providers[0].source
    else {
        unreachable!()
    };
    vault.connection.route = firemage_wire::OutboundRoute::Proxy {
        proxy: "upstream".into(),
    };
    assert!(
        apply_credential_bootstrap(&runtime, &owner, &doc)
            .await
            .is_err()
    );
    let other = firemage_queries::add_user(&runtime.db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    apply_credential_bootstrap(&runtime, &owner, &document())
        .await
        .unwrap();
    let mut foreign = document();
    foreign.credential_providers.clear();
    foreign.upstream_proxies.clear();
    foreign.secrets.retain(|name| name != "bootstrap");
    assert!(
        apply_credential_bootstrap(&runtime, &other, &foreign)
            .await
            .is_err()
    );
    assert!(
        runtime
            .catalog_credential_providers(&other)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        runtime
            .secrets()
            .await
            .unwrap()
            .list(&other)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn failed_proxy_publication_reports_prior_bootstrap_writes_and_retries_idempotently() {
    let (_dir, runtime, owner) = fixture().await;
    let mut doc = document();
    doc.upstream_proxies[0].proxy.ca_pem = Some("invalid certificate".into());
    let failure = apply_credential_bootstrap(&runtime, &owner, &doc)
        .await
        .unwrap_err();
    let failed = failure.failed.as_ref().unwrap();
    assert_eq!(failed.section, "upstream_proxies");
    assert_eq!(failed.key, "upstream");
    assert_eq!(failure.applied.credential_providers.len(), 1);
    assert_eq!(failure.applied.secret_sources.len(), 1);
    assert!(failure.applied.upstream_proxies.is_empty());
    let provider_id = failure.applied.credential_providers[0].id.clone();
    assert!(
        runtime
            .catalog_proxies(Some(&owner))
            .await
            .unwrap()
            .is_empty()
    );

    doc.upstream_proxies[0].proxy.ca_pem = None;
    let retry = apply_credential_bootstrap(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(retry.credential_providers[0].id, provider_id);
    assert_eq!(
        retry.credential_providers[0].action,
        AppliedAction::Unchanged
    );
    assert_eq!(retry.secret_sources[0].action, AppliedAction::Unchanged);
    assert_eq!(retry.upstream_proxies[0].action, AppliedAction::Created);
}
