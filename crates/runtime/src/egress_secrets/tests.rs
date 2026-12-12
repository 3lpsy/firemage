use crate::Runtime;
use firemage_request_signing::SecretResolver;

#[tokio::test]
async fn provider_signing_is_owner_scoped_and_live_snapshots_revoke_on_rotation() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "signer".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let foreign = firemage_queries::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().to_owned()),
            ..Default::default()
        },
    );
    let vault = runtime.secrets().await.unwrap();
    vault.put(&owner, "access", "AKIAEXAMPLE").await.unwrap();
    vault
        .put(&owner, "key", "private-signing-key")
        .await
        .unwrap();
    let input = serde_json::from_value(serde_json::json!({"name":"aws", "source":{
        "kind":"stored-aws", "access_key_secret":"access", "secret_key_secret":"key"
    }}))
    .unwrap();
    let provider = runtime
        .create_credential_provider(&owner, input)
        .await
        .unwrap();
    let signing = firemage_request_signing::SigningConfig::AwsProvider {
        region: "us-east-1".into(),
        service: "s3".into(),
        provider: provider.id.clone(),
    };
    let operation =
        firemage_outbound::OperationSecrets::new(runtime.egress_secrets(&owner).await.unwrap())
            .await
            .unwrap();
    let mut headers = Default::default();
    firemage_request_signing::apply(
        &operation,
        &Default::default(),
        Some(&signing),
        "GET",
        "https://example.s3.amazonaws.com/object",
        &mut headers,
        &[],
    )
    .await
    .unwrap();
    assert!(
        headers["authorization"]
            .to_str()
            .unwrap()
            .contains("Credential=AKIAEXAMPLE/")
    );
    assert!(
        !format!("{:?}", operation.resolve_aws(&provider.id).await.unwrap())
            .contains("private-signing-key")
    );
    let foreign_resolver = runtime.egress_secrets(&foreign).await.unwrap();
    assert!(foreign_resolver.resolve_aws(&provider.id).await.is_err());
    vault
        .put(&owner, "key", "rotated-signing-key")
        .await
        .unwrap();
    assert!(operation.ensure_authorized().await.is_err());
    let fresh = runtime.egress_secrets(&owner).await.unwrap();
    assert!(fresh.resolve_aws(&provider.id).await.is_ok());
    let input = serde_json::from_value(
        serde_json::json!({"alias":"signed", "policy":{"http":{"rules":[{
            "host":"example.s3.amazonaws.com", "scheme":"https", "signing":signing,
            "connection":{"route":{"mode":"direct"}}
        }]}}}),
    )
    .unwrap();
    let policy = runtime.create_egress_policy(&owner, input).await.unwrap();
    assert!(
        runtime
            .delete_credential_provider(&owner, &provider.id)
            .await
            .is_err()
    );
    runtime
        .delete_egress_policy(&owner, &policy.id)
        .await
        .unwrap();
    runtime
        .delete_credential_provider(&owner, &provider.id)
        .await
        .unwrap();
    assert!(fresh.resolve_aws(&provider.id).await.is_err());
}
