use super::*;

#[test]
fn changing_sources_does_not_send_hidden_references() {
    let mut form = ProviderForm {
        name: "storage".into(),
        metadata: true,
        profile: "instance-storage".into(),
        access: "access".into(),
        secret: "secret".into(),
        token: "session".into(),
        preserved_source: None,
    };
    assert_eq!(
        form.input(None).unwrap().source,
        ProviderSource::Ec2ImdsV2 {
            profile: "instance-storage".into()
        }
    );
    form.metadata = false;
    assert_eq!(
        form.input(None).unwrap().source.secret_names(),
        ["access", "secret", "session"]
    );
    form.access.clear();
    assert!(form.input(None).is_err());
}

/// New names follow the alias rule; an edit may keep the stored one.
#[test]
fn names_follow_the_rule_unless_kept() {
    let form = ProviderForm {
        name: "object_store".into(),
        metadata: true,
        profile: "instance-storage".into(),
        ..ProviderForm::default()
    };
    let error = form.input(None).unwrap_err();
    assert!(
        error.starts_with("credential provider name must be"),
        "{error}"
    );
    assert!(form.input(Some("object_store")).is_ok());
}

#[test]
fn references_roundtrip_without_credential_values() {
    let row = CredentialProvider {
        id: "id".into(),
        owner_id: "owner".into(),
        revision: 3,
        input: CredentialProviderInput {
            name: "storage".into(),
            source: ProviderSource::StoredAws {
                access_key_secret: "access".into(),
                secret_key_secret: "secret".into(),
                session_token_secret: None,
            },
        },
    };
    assert_eq!(
        ProviderForm::from_provider(&row)
            .input(None)
            .unwrap()
            .source,
        row.input.source
    );
}

#[test]
fn vault_source_roundtrips_and_switching_drops_vault_references() {
    let row = CredentialProvider {
        id: "vault-id".into(),
        owner_id: "owner".into(),
        revision: 4,
        input: CredentialProviderInput {
            name: "vault".into(),
            source: ProviderSource::VaultKv(firemage_wire::VaultProvider {
                address: "https://vault.example".into(),
                token_secret: "vault-token".into(),
                namespace: Some("team".into()),
                ca_secret: Some("vault-ca".into()),
                connection: firemage_wire::OutboundConnection {
                    route: firemage_wire::OutboundRoute::Proxy {
                        proxy: "proxy-id".into(),
                    },
                    dns: None,
                },
                cache_ttl_seconds: 30,
            }),
        },
    };
    let mut form = ProviderForm::from_provider(&row);
    assert_eq!(form.input(None).unwrap(), row.input);
    form.preserved_source = None;
    form.metadata = true;
    form.profile = "instance".into();
    assert_eq!(
        form.input(None).unwrap().source,
        ProviderSource::Ec2ImdsV2 {
            profile: "instance".into()
        }
    );
    form.metadata = false;
    form.access = "access".into();
    form.secret = "secret".into();
    assert_eq!(
        form.input(None).unwrap().source.secret_names(),
        ["access", "secret"]
    );
}
