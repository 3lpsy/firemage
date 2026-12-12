use crate::{Vault, VaultRequest, VaultTransport};
use firemage_wire::{SecretSourceUpdate, VaultKvEngine, VaultKvSource};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::{Mutex, Notify, Semaphore};

struct MockVault {
    requests: AtomicUsize,
    document: Mutex<serde_json::Value>,
    hold: Mutex<Option<Arc<Semaphore>>>,
    entered: Notify,
    delegated: Mutex<Vec<bool>>,
}
impl MockVault {
    fn new() -> Self {
        Self {
            requests: AtomicUsize::new(0),
            document: Mutex::new(serde_json::json!({
                "data":{"data":{"access":"AKIA-ONE", "secret":"private\nkey\n"},
                    "metadata":{"version":1,"destroyed":false,"deletion_time":""}}
            })),
            hold: Mutex::new(None),
            entered: Notify::new(),
            delegated: Mutex::new(Vec::new()),
        }
    }
}
#[async_trait::async_trait]
impl VaultTransport for MockVault {
    async fn read(&self, request: VaultRequest) -> anyhow::Result<serde_json::Value> {
        assert_eq!(
            request.url.as_str(),
            "https://vault.example.test/v1/secret/data/app"
        );
        assert_eq!(request.token.expose(), "bootstrap-token");
        self.delegated
            .lock()
            .await
            .push(request.delegated_hosts.is_allowed("vault.example.test"));
        self.requests.fetch_add(1, Ordering::SeqCst);
        let hold = self.hold.lock().await.take();
        self.entered.notify_one();
        if let Some(hold) = hold {
            let _permit = hold.acquire().await?;
        }
        Ok(self.document.lock().await.clone())
    }
}

async fn fixture(ttl: u16) -> (tempfile::TempDir, Vault, String, String, Arc<MockVault>) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let remote = Arc::new(MockVault::new());
    let vault = Vault::new(db, directory.path())
        .await
        .unwrap()
        .with_transport(remote.clone());
    vault
        .put(&owner, "bootstrap", "bootstrap-token")
        .await
        .unwrap();
    let input = serde_json::from_value(serde_json::json!({"name":"vault", "source":{
        "kind":"vault-kv", "address":"https://vault.example.test", "token_secret":"bootstrap",
        "cache_ttl_seconds":ttl, "connection":{"route":{"mode":"direct"}}
    }}))
    .unwrap();
    let provider = firemage_queries::insert_credential_provider(&vault.db, &owner, &input)
        .await
        .unwrap()
        .id;
    for (name, field) in [("access", "access"), ("secret", "secret")] {
        vault
            .put_source(&owner, name, &source(&provider, field, None))
            .await
            .unwrap();
    }
    (directory, vault, owner, provider, remote)
}
fn source(provider: &str, field: &str, revision: Option<u64>) -> SecretSourceUpdate {
    SecretSourceUpdate {
        revision,
        source: VaultKvSource {
            provider: provider.into(),
            engine: VaultKvEngine::V2,
            mount: "secret".into(),
            path: "app".into(),
            field: field.into(),
            version: None,
        },
    }
}

#[tokio::test]
async fn batch_reads_one_document_preserves_bytes_and_local_rotation_revokes_cached_values() {
    let (_dir, vault, owner, _, remote) = fixture(60).await;
    let batch = vault
        .resolve_batch(&owner, &["access".into(), "secret".into()])
        .await
        .unwrap();
    assert_eq!(batch.value("access").unwrap(), "AKIA-ONE");
    assert_eq!(batch.value("secret").unwrap(), "private\nkey\n");
    assert_eq!(remote.requests.load(Ordering::SeqCst), 1);
    assert!(!format!("{batch:?}").contains("AKIA-ONE"));
    assert_eq!(
        vault.resolve(&owner, "access").await.unwrap().into_inner(),
        "AKIA-ONE"
    );
    assert_eq!(remote.requests.load(Ordering::SeqCst), 1);
    let metadata = vault.put(&owner, "access", "replacement").await.unwrap();
    assert_eq!(metadata.revision, 2);
    assert!(matches!(
        metadata.source,
        firemage_wire::SecretSource::Stored
    ));
    assert!(vault.ensure_current(&owner, &batch.stamp).await.is_err());
    assert_eq!(
        vault.resolve(&owner, "access").await.unwrap().into_inner(),
        "replacement"
    );
    let row = firemage_queries::secret(&vault.db, &owner, "access")
        .await
        .unwrap();
    assert!(row.source.is_none());
    assert!(row.ciphertext.starts_with("v1:"));
}

#[tokio::test]
async fn zero_cache_ttl_retains_only_the_current_batch_and_references_are_not_reads() {
    let (_dir, vault, owner, _, remote) = fixture(0).await;
    assert_eq!(remote.requests.load(Ordering::SeqCst), 0);
    let listing = vault.list(&owner).await.unwrap();
    assert_eq!(listing.len(), 3);
    assert_eq!(remote.requests.load(Ordering::SeqCst), 0);
    let batch = vault
        .resolve_batch(&owner, &["access".into(), "secret".into()])
        .await
        .unwrap();
    assert!(!batch.stamp.is_cacheable);
    assert!(batch.stamp.expires_at.is_none());
    assert_eq!(remote.requests.load(Ordering::SeqCst), 1);
    vault.resolve(&owner, "access").await.unwrap().into_inner();
    assert_eq!(remote.requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn source_mutation_during_remote_read_cannot_publish_the_old_value() {
    let (_dir, vault, owner, _, remote) = fixture(60).await;
    let gate = Arc::new(Semaphore::new(0));
    *remote.hold.lock().await = Some(gate.clone());
    let task = {
        let vault = vault.clone();
        let owner = owner.clone();
        tokio::spawn(async move { vault.resolve(&owner, "access").await })
    };
    remote.entered.notified().await;
    vault
        .put(&owner, "access", "new-local-value")
        .await
        .unwrap();
    gate.add_permits(1);
    assert!(task.await.unwrap().is_err());
    assert_eq!(
        vault.resolve(&owner, "access").await.unwrap().into_inner(),
        "new-local-value"
    );
    assert_eq!(remote.requests.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cancelled_fetcher_releases_singleflight_and_refresh_invalidates_old_stamps() {
    let (_dir, vault, owner, _, remote) = fixture(60).await;
    *remote.hold.lock().await = Some(Arc::new(Semaphore::new(0)));
    let task = {
        let vault = vault.clone();
        let owner = owner.clone();
        tokio::spawn(async move { vault.resolve(&owner, "access").await })
    };
    remote.entered.notified().await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let batch = vault
        .resolve_batch(&owner, &["access".into()])
        .await
        .unwrap();
    assert_eq!(remote.requests.load(Ordering::SeqCst), 2);
    vault.refresh(&owner, "access").await.unwrap();
    assert!(vault.ensure_current(&owner, &batch.stamp).await.is_err());
    vault.resolve(&owner, "access").await.unwrap().into_inner();
    assert_eq!(remote.requests.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn durable_refresh_invalidates_other_store_cache_and_held_responses() {
    let (dir, vault, owner, _, remote) = fixture(60).await;
    let first = vault
        .resolve_batch(&owner, &["access".into()])
        .await
        .unwrap();
    let reopened = Vault::new(vault.db.clone(), dir.path())
        .await
        .unwrap()
        .with_transport(remote.clone());
    reopened.refresh(&owner, "access").await.unwrap();
    assert!(vault.ensure_current(&owner, &first.stamp).await.is_err());
    assert_eq!(
        vault.resolve(&owner, "access").await.unwrap().into_inner(),
        "AKIA-ONE"
    );
    assert_eq!(remote.requests.load(Ordering::SeqCst), 2);

    reopened.refresh(&owner, "access").await.unwrap();
    let gate = Arc::new(Semaphore::new(0));
    *remote.hold.lock().await = Some(gate.clone());
    let task = {
        let vault = vault.clone();
        let owner = owner.clone();
        tokio::spawn(async move { vault.resolve(&owner, "access").await })
    };
    // Earlier calls left a Notify permit, so the request counter identifies this held fetch.
    while remote.requests.load(Ordering::SeqCst) < 3 {
        remote.entered.notified().await;
    }
    reopened.refresh(&owner, "access").await.unwrap();
    gate.add_permits(1);
    assert!(task.await.unwrap().is_err());
    assert_eq!(
        vault.resolve(&owner, "access").await.unwrap().into_inner(),
        "AKIA-ONE"
    );
    assert_eq!(remote.requests.load(Ordering::SeqCst), 4);
    assert_eq!(
        firemage_queries::secret_refresh_generation(&vault.db, &owner)
            .await
            .unwrap(),
        3
    );
    let latest = reopened
        .resolve_batch(&owner, &["access".into()])
        .await
        .unwrap();
    vault.ensure_current(&owner, &latest.stamp).await.unwrap();
}

#[tokio::test]
async fn source_and_proxy_dependency_cycles_and_foreign_providers_are_rejected() {
    let (_dir, vault, owner, provider, remote) = fixture(60).await;
    assert!(
        vault
            .put_source(&owner, "bootstrap", &source(&provider, "access", Some(1)))
            .await
            .is_err()
    );
    let foreign = firemage_queries::add_user(&vault.db, "foreign".into(), None, false, None)
        .await
        .unwrap();
    assert!(
        vault
            .put_source(&foreign.id, "bad", &source(&provider, "access", None))
            .await
            .is_err()
    );
    let input = serde_json::from_value(serde_json::json!({"alias":"proxy", "proxy":{
        "url":"http://proxy.example.test:3128", "dns":"server", "username":"user", "password":{"secret":"secret"}
    }})).unwrap();
    let proxy = firemage_queries::insert_upstream_proxy(&vault.db, &owner, &input)
        .await
        .unwrap();
    let row = firemage_queries::credential_provider(&vault.db, &owner, &provider)
        .await
        .unwrap();
    let mut source: firemage_wire::ProviderSource = serde_json::from_str(&row.spec).unwrap();
    let firemage_wire::ProviderSource::VaultKv(settings) = &mut source else {
        panic!()
    };
    settings.connection.route = firemage_wire::OutboundRoute::Proxy { proxy: proxy.id };
    let update = firemage_wire::CredentialProviderUpdate {
        revision: 1,
        input: firemage_wire::CredentialProviderInput {
            name: row.name,
            source,
        },
    };
    assert!(
        firemage_queries::update_credential_provider(&vault.db, &owner, &provider, &update)
            .await
            .is_err()
    );
    assert_eq!(remote.requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn concurrent_readers_share_one_document_and_recreated_sources_revoke_stamps() {
    let (_dir, vault, owner, provider, remote) = fixture(60).await;
    let gate = Arc::new(Semaphore::new(0));
    *remote.hold.lock().await = Some(gate.clone());
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let vault = vault.clone();
        let owner = owner.clone();
        tasks.push(tokio::spawn(async move {
            vault.resolve_batch(&owner, &["access".into()]).await
        }));
    }
    remote.entered.notified().await;
    gate.add_permits(1);
    let mut stamp = None;
    for task in tasks {
        let batch = task.await.unwrap().unwrap();
        assert_eq!(batch.value("access").unwrap(), "AKIA-ONE");
        stamp = Some(batch.stamp);
    }
    assert_eq!(remote.requests.load(Ordering::SeqCst), 1);
    assert!(vault.delete(&owner, "access").await.unwrap());
    vault
        .put_source(&owner, "access", &source(&provider, "access", None))
        .await
        .unwrap();
    assert!(vault.ensure_current(&owner, &stamp.unwrap()).await.is_err());
    assert_eq!(
        vault.resolve(&owner, "access").await.unwrap().into_inner(),
        "AKIA-ONE"
    );
    assert_eq!(remote.requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn disabled_accounts_fail_and_locked_direct_access_requires_explicit_capability() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::ensure_direct_owner(&db).await.unwrap().id;
    let vault = Vault::new(db, directory.path()).await.unwrap();
    vault.put(&owner, "direct", "local").await.unwrap();
    assert!(vault.resolve(&owner, "direct").await.is_err());
    assert!(vault.resolve_batch(&owner, &[]).await.is_err());
    assert_eq!(
        vault
            .with_direct_owner()
            .resolve(&owner, "direct")
            .await
            .unwrap()
            .expose(),
        "local"
    );
}

#[tokio::test]
async fn header_injection_tracks_transitive_dependencies_for_the_live_connection() {
    let (_dir, vault, owner, _, remote) = fixture(60).await;
    let operation = firemage_outbound::OperationSecrets::new(Arc::new(vault.scoped(owner.clone())))
        .await
        .unwrap();
    let injections = std::collections::BTreeMap::from([(
        "Authorization".into(),
        firemage_request_signing::ValueSource::Secret {
            secret: "access".into(),
            prefix: "Bearer ".into(),
        },
    )]);
    let mut headers = Default::default();
    firemage_request_signing::apply(
        &operation,
        &injections,
        None,
        "GET",
        "https://service.example.test/",
        &mut headers,
        &[],
    )
    .await
    .unwrap();
    assert_eq!(headers["Authorization"], "Bearer AKIA-ONE");
    assert_eq!(remote.requests.load(Ordering::SeqCst), 1);
    operation.ensure_authorized().await.unwrap();
    vault.put(&owner, "bootstrap", "rotated").await.unwrap();
    assert!(operation.ensure_authorized().await.is_err());
}

#[test]
fn uncached_dependency_preserves_another_dependency_deadline() {
    let mut context = crate::resolution_context::ResolutionContext::new("owner", 0);
    context.limit_ttl(1);
    let deadline = context.stamp.expires_at;
    context.limit_ttl(0);
    assert!(!context.stamp.is_cacheable);
    assert_eq!(context.stamp.expires_at, deadline);
}

#[tokio::test]
async fn stored_replacement_compares_source_revision_inside_writer_transaction() {
    let (_dir, vault, owner, provider, remote) = fixture(60).await;
    let current = vault
        .put_source(&owner, "access", &source(&provider, "secret", Some(1)))
        .await
        .unwrap();
    assert_eq!(current.revision, 2);
    let stale = vault
        .put_if_revision(&owner, "access", "stale", Some(1))
        .await
        .unwrap_err();
    assert!(stale.is::<firemage_queries::CatalogRevisionConflict>());
    let row = firemage_queries::secret(&vault.db, &owner, "access")
        .await
        .unwrap();
    assert_eq!(row.revision, 2);
    assert!(row.source.is_some());
    assert!(row.ciphertext.is_empty());
    let stored = vault
        .put_if_revision(&owner, "access", "replacement", Some(2))
        .await
        .unwrap();
    assert_eq!(stored.revision, 3);
    assert!(matches!(stored.source, firemage_wire::SecretSource::Stored));
    assert_eq!(
        vault.resolve(&owner, "access").await.unwrap().into_inner(),
        "replacement"
    );
    assert_eq!(remote.requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn concurrent_provider_edits_cannot_commit_both_halves_of_a_secret_cycle() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("graph.db").display()
    );
    let db = firemage_queries::connect(&url).await.unwrap();
    let other_pool = firemage_queries::connect(&url).await.unwrap();
    let owner = firemage_queries::add_user(&db, "graph-owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let remote = Arc::new(MockVault::new());
    let vault = Vault::new(db.clone(), directory.path())
        .await
        .unwrap()
        .with_transport(remote.clone());
    vault
        .put(&owner, "bootstrap", "bootstrap-token")
        .await
        .unwrap();
    let mut providers = Vec::new();
    for name in ["first", "second"] {
        let input = serde_json::from_value(serde_json::json!({"name":name, "source":{
            "kind":"vault-kv", "address":"https://vault.example.test",
            "token_secret":"bootstrap", "connection":{"route":{"mode":"direct"}}
        }}))
        .unwrap();
        let row = firemage_queries::insert_credential_provider(&db, &owner, &input)
            .await
            .unwrap();
        vault
            .put_source(&owner, name, &source(&row.id, "access", None))
            .await
            .unwrap();
        providers.push(row);
    }
    let update = |row: &firemage_orm::credential_providers::Model, token: &str| {
        let mut source: firemage_wire::ProviderSource = serde_json::from_str(&row.spec).unwrap();
        let firemage_wire::ProviderSource::VaultKv(provider) = &mut source else {
            panic!()
        };
        provider.token_secret = token.into();
        firemage_wire::CredentialProviderUpdate {
            revision: 1,
            input: firemage_wire::CredentialProviderInput {
                name: row.name.clone(),
                source,
            },
        }
    };
    let first = update(&providers[0], "second");
    let second = update(&providers[1], "first");
    let (left, right) = tokio::join!(
        firemage_queries::update_credential_provider(&db, &owner, &providers[0].id, &first),
        firemage_queries::update_credential_provider(
            &other_pool,
            &owner,
            &providers[1].id,
            &second
        ),
    );
    let (accepted, rejected) = match (left, right) {
        (Ok(row), Err(error)) | (Err(error), Ok(row)) => (row, error),
        _ => panic!("exactly one competing cycle edit must succeed"),
    };
    assert_eq!(accepted.owner_id, owner);
    assert_eq!(accepted.revision, 2);
    assert!(rejected.to_string().contains("cycle"), "{rejected:#}");
    let rows = firemage_queries::credential_providers(&db, &owner)
        .await
        .unwrap();
    assert_eq!(rows.iter().map(|row| row.revision).sum::<i64>(), 3);
    firemage_queries::ensure_secret_graph_replacements(&other_pool, &owner, &[])
        .await
        .unwrap();
    assert_eq!(remote.requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn proxied_reads_carry_name_grants_that_follow_the_proxy_alias() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let other = firemage_queries::add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let remote = Arc::new(MockVault::new());
    let grant = serde_json::from_value(serde_json::json!({"owner_username":"owner",
        "proxy_alias":"gateway", "hosts":["vault.example.test"]}))
    .unwrap();
    let vault = Vault::new(db, directory.path())
        .await
        .unwrap()
        .with_remote(remote.clone(), vec![grant]);
    let proxy_input = |alias: &str| {
        serde_json::from_value::<firemage_wire::UpstreamProxyInput>(serde_json::json!({
            "alias":alias, "proxy":{"url":"http://proxy.example.test:3128", "dns":"proxy"}
        }))
        .unwrap()
    };
    for user in [&owner, &other] {
        vault
            .put(user, "bootstrap", "bootstrap-token")
            .await
            .unwrap();
        let proxy =
            firemage_queries::insert_upstream_proxy(&vault.db, user, &proxy_input("gateway"))
                .await
                .unwrap();
        let input = serde_json::from_value(serde_json::json!({"name":"vault", "source":{
            "kind":"vault-kv", "address":"https://vault.example.test", "token_secret":"bootstrap",
            "cache_ttl_seconds":60, "connection":{"route":{"mode":"proxy","proxy":proxy.id},"dns":"proxy"}
        }}))
        .unwrap();
        let provider = firemage_queries::insert_credential_provider(&vault.db, user, &input)
            .await
            .unwrap()
            .id;
        vault
            .put_source(user, "access", &source(&provider, "access", None))
            .await
            .unwrap();
        vault.resolve(user, "access").await.unwrap().into_inner();
        if user == &owner {
            firemage_queries::update_upstream_proxy(
                &vault.db,
                user,
                &proxy.id,
                &firemage_wire::UpstreamProxyUpdate {
                    revision: proxy.revision as u64,
                    input: proxy_input("renamed"),
                },
            )
            .await
            .unwrap();
            vault.resolve(user, "access").await.unwrap().into_inner();
        }
    }
    // The owner's read is delegated until the rename; the other owner's same alias never is.
    assert_eq!(*remote.delegated.lock().await, [true, false, false]);
}
