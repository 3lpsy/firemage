use firemage_wire::{CredentialProviderInput, EgressPolicyInput, UpstreamProxyInput};
use serde_json::json;

async fn fixture() -> (crate::DatabaseConnection, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    for name in ["aws-key", "aws-secret", "token", "proxy-ca", "proxy-pass"] {
        crate::put_secret(&db, &owner, name, "opaque".into())
            .await
            .unwrap();
    }
    (db, owner)
}
async fn refused(db: &crate::DatabaseConnection, owner: &str, name: &str) -> String {
    let error = crate::delete_secret(db, owner, name).await.unwrap_err();
    assert!(error.is::<crate::CatalogInUse>());
    assert!(crate::secret(db, owner, name).await.is_ok());
    error.to_string()
}

#[tokio::test]
async fn delete_refuses_every_catalog_referrer() {
    let (db, owner) = fixture().await;
    let provider: CredentialProviderInput = serde_json::from_value(json!({
        "name":"storage", "source":{"kind":"stored-aws", "access_key_secret":"aws-key", "secret_key_secret":"aws-secret"}
    }))
    .unwrap();
    let provider = crate::insert_credential_provider(&db, &owner, &provider)
        .await
        .unwrap();
    let policy = EgressPolicyInput {
        alias: "api".into(),
        policy: serde_json::from_value(json!({"http":{"rules":[{"host":"example.com","headers":{"authorization":{"secret":"token","prefix":"Bearer "}}}]}})).unwrap(),
    };
    let policy = crate::insert_egress_policy(&db, &owner, &policy)
        .await
        .unwrap();
    let proxy = UpstreamProxyInput {
        alias: "corp".into(),
        proxy: firemage_wire::UpstreamProxy {
            ca_secret: None,
            udp: None,
            delegated_dns_hosts: Default::default(),
            dns: firemage_wire::DestinationDns::Proxy,
            url: "http://proxy.example:3128".into(),
            username: Some(firemage_wire::ValueSource::Literal("user".into())),
            password: Some(firemage_wire::ValueSource::Secret {
                secret: "proxy-pass".into(),
                prefix: String::new(),
            }),
            ca_pem: None,
        },
        ca_secret: Some("proxy-ca".into()),
    };
    let proxy = crate::insert_upstream_proxy(&db, &owner, &proxy)
        .await
        .unwrap();

    assert!(
        refused(&db, &owner, "aws-key")
            .await
            .contains("credential provider storage")
    );
    assert!(
        refused(&db, &owner, "token")
            .await
            .contains("egress policy api")
    );
    assert!(
        refused(&db, &owner, "proxy-ca")
            .await
            .contains("upstream proxy corp")
    );
    assert!(
        refused(&db, &owner, "proxy-pass")
            .await
            .contains("upstream proxy corp")
    );

    crate::delete_credential_provider(&db, &owner, &provider.id)
        .await
        .unwrap();
    crate::delete_egress_policy(&db, &owner, &policy.id)
        .await
        .unwrap();
    crate::delete_upstream_proxy(&db, &owner, &proxy.id)
        .await
        .unwrap();
    for name in ["aws-key", "token", "proxy-ca", "proxy-pass"] {
        assert!(crate::delete_secret(&db, &owner, name).await.unwrap());
    }
}

async fn vm(
    db: &crate::DatabaseConnection,
    owner: &str,
    name: &str,
    mut spec: serde_json::Value,
) -> firemage_orm::vms::Model {
    spec["name"] = name.into();
    crate::insert_vm(
        db,
        owner,
        name,
        spec.to_string(),
        format!("/tmp/{name}.sock"),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn delete_refuses_each_typed_vm_secret_consumer_until_vm_is_removed() {
    let (db, owner) = fixture().await;
    let registry = json!({
        "kind":"oci", "image":"registry.example/image:latest",
        "registry":{"auth":{"kind":"basic", "username":"reader", "password_secret":"token"}}
    });
    let cases = [
        json!({"environment":{"TOKEN":{"secret":"token"}}}),
        json!({"secret_attachments":[{"secret":"token","destination":"/run/key"}]}),
        json!({"egress":{"http":{"rules":[{"host":"example.com","headers":{"authorization":{"secret":"token"}}}]}}}),
        json!({"kernel":registry}),
        json!({"rootfs":registry}),
        json!({"initrd":registry}),
        json!({"drives":[{"id":"data","asset":registry}]}),
        json!({"rootfs":{"kind":"oci","image":"registry.example/image:latest","registry":{"auth":{"kind":"bearer","token_secret":"token"}}}}),
        json!({"rootfs":{"kind":"oci","image":"registry.example/image:latest","registry":{"ca_secret":"token"}}}),
    ];
    for (index, spec) in cases.into_iter().enumerate() {
        let name = format!("consumer-{index}");
        let row = vm(&db, &owner, &name, spec).await;
        assert_eq!(
            crate::secret_referrers(&db, &owner, "token").await.unwrap(),
            vec![format!("VM {name}")]
        );
        assert!(refused(&db, &owner, "token").await.contains(&name));
        crate::delete_vm(&db, &owner, &row.id).await.unwrap();
    }
    assert!(crate::delete_secret(&db, &owner, "token").await.unwrap());
}

#[tokio::test]
async fn vm_secret_inventory_is_owner_scoped_and_ignores_literal_metadata() {
    let (db, owner) = fixture().await;
    let other = crate::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    vm(
        &db,
        &other,
        "foreign",
        json!({"environment":{"TOKEN":{"secret":"token"}}}),
    )
    .await;
    vm(
        &db,
        &owner,
        "literals",
        json!({
            "metadata":{"secret":"token","token_secret":"token"},
            "environment":{"TOKEN":"token"},
            "files":[{"path":"config","content":"token"}]
        }),
    )
    .await;
    assert!(
        crate::secret_referrers(&db, &owner, "token")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(crate::delete_secret(&db, &owner, "token").await.unwrap());
}

#[tokio::test]
async fn malformed_owner_vm_blocks_reference_inventory_without_echoing_values() {
    use sea_orm::{ActiveModelTrait, Set};
    let (db, owner) = fixture().await;
    let row = vm(&db, &owner, "broken", json!({})).await;
    let id = row.id.clone();
    let mut model: firemage_orm::vms::ActiveModel = row.into();
    model.spec = Set(
        json!({"name":"broken","environment":{"TOKEN":{"secret":123}},"userdata":"private-value"})
            .to_string(),
    );
    model.update(&db).await.unwrap();
    let error = crate::delete_secret(&db, &owner, "token")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains(&id));
    assert!(error.contains("repair its stored configuration"));
    assert!(!error.contains("private-value"));
    assert!(crate::secret(&db, &owner, "token").await.is_ok());
}
