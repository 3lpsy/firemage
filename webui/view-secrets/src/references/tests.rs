use super::*;
use firemage_wire::CredentialProviderInput;

fn provider(id: &str, source: ProviderSource) -> CredentialProvider {
    CredentialProvider {
        id: id.into(),
        owner_id: "owner".into(),
        revision: 1,
        input: CredentialProviderInput {
            name: id.into(),
            source,
        },
    }
}

fn stored(access: &str, token: Option<&str>) -> ProviderSource {
    ProviderSource::StoredAws {
        access_key_secret: access.into(),
        secret_key_secret: "storage-secret".into(),
        session_token_secret: token.map(Into::into),
    }
}

#[test]
fn sources_describe_their_references() {
    let profile = ProviderSource::Ec2ImdsV2 {
        profile: "storage-role".into(),
    };
    assert_eq!(source_label(&profile), "EC2 instance profile");
    assert_eq!(source_detail(&profile), "storage-role");
    let source = stored("storage-access", Some("storage-token"));
    assert_eq!(source_label(&source), "Stored secrets");
    assert_eq!(
        source_detail(&source),
        "storage-access, storage-secret, storage-token"
    );
}

#[test]
fn providers_using_matches_every_secret_reference() {
    let providers = [
        provider("keys", stored("storage-access", None)),
        provider("session", stored("other-access", Some("storage-access"))),
        provider(
            "profile",
            ProviderSource::Ec2ImdsV2 {
                profile: "storage-access".into(),
            },
        ),
    ];
    let ids = |name| {
        providers_using(name, &providers)
            .into_iter()
            .map(|provider| provider.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("storage-access"), ["keys", "session"]);
    assert_eq!(ids("storage-secret"), ["keys", "session"]);
    assert!(ids("storage").is_empty());
}
