use super::*;
use crate::written_headers;
use crate::{SigningConfig, ValueSource};
use std::collections::BTreeMap;
struct Secrets;
#[async_trait::async_trait]
impl SecretResolver for Secrets {
    async fn resolve(&self, name: &str) -> anyhow::Result<crate::Secret<String>> {
        match name {
            "key" => Ok(String::from("test-key").into()),
            "aws" => Ok(String::from("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY").into()),
            _ => anyhow::bail!("sensitive upstream failure"),
        }
    }
}
#[test]
fn rfc4231_hmac_sha256_vector() {
    assert_eq!(
        hex::encode(super::apply::hmac(&[0x0b; 20], b"Hi There").unwrap()),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
}

#[tokio::test]
async fn hmac_verifies_the_exact_http_target() {
    use sha2::{Digest, Sha256};
    let signing = SigningConfig::HmacSha256 {
        key: ValueSource::Secret {
            secret: "key".into(),
            prefix: String::new(),
        },
        header: "x-signature".into(),
        prefix: String::new(),
    };
    for target in ["/allowed?name=O'Reilly", "/allowed?name=O%27Reilly", "/?"] {
        let mut headers = http::HeaderMap::new();
        apply(
            &Secrets,
            &BTreeMap::new(),
            Some(&signing),
            "GET",
            &format!("https://example.com{target}"),
            &mut headers,
            b"",
        )
        .await
        .unwrap();
        let timestamp = headers["x-firemage-date"].to_str().unwrap();
        let message = format!(
            "GET\n{target}\n{timestamp}\n{}",
            hex::encode(Sha256::digest(b""))
        );
        let expected = hex::encode(super::apply::hmac(b"test-key", message.as_bytes()).unwrap());
        assert_eq!(headers["x-signature"].to_str().unwrap(), expected);
    }
}
#[tokio::test]
async fn injection_replaces_headers_and_masks_secret_errors() {
    let mut headers = http::HeaderMap::new();
    headers.append("authorization", "guest".parse().unwrap());
    headers.append("authorization", "duplicate".parse().unwrap());
    let injections = BTreeMap::from([(
        "Authorization".into(),
        ValueSource::Secret {
            secret: "key".into(),
            prefix: "Bearer ".into(),
        },
    )]);
    apply(
        &Secrets,
        &injections,
        None,
        "GET",
        "https://example.com/",
        &mut headers,
        b"",
    )
    .await
    .unwrap();
    assert_eq!(headers.get_all("authorization").iter().count(), 1);
    assert_eq!(headers["authorization"], "Bearer test-key");
    assert!(headers["authorization"].is_sensitive());
    let error = resolve(
        &ValueSource::Secret {
            secret: "absent".into(),
            prefix: String::new(),
        },
        &Secrets,
    )
    .await
    .unwrap_err();
    assert!(!error.to_string().contains("sensitive upstream"));
}
#[tokio::test]
async fn s3_published_get_object_signature() {
    let config = SigningConfig::AwsSigv4 {
        region: "us-east-1".into(),
        service: "s3".into(),
        access_key: ValueSource::Literal("AKIAIOSFODNN7EXAMPLE".into()),
        secret_key: ValueSource::Secret {
            secret: "aws".into(),
            prefix: String::new(),
        },
        session_token: None,
    };
    let mut headers = http::HeaderMap::new();
    headers.insert("range", "bytes=0-9".parse().unwrap());
    super::aws::apply(
        &Secrets,
        &config,
        "GET",
        "https://examplebucket.s3.amazonaws.com/test.txt",
        &mut headers,
        b"",
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1369353600),
    )
    .await
    .unwrap();
    assert_eq!(headers["x-amz-date"], "20130524T000000Z");
    assert!(
        headers["authorization"].to_str().unwrap().ends_with(
            "Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        )
    );
}
#[test]
fn invalid_policy_cannot_override_transport_or_embed_signing_keys() {
    assert!(
        crate::validate(
            &BTreeMap::from([("Host".into(), ValueSource::Literal("attacker".into()))]),
            None
        )
        .is_err()
    );
    let config = SigningConfig::HmacSha256 {
        key: ValueSource::Literal("plaintext".into()),
        header: "x-signature".into(),
        prefix: String::new(),
    };
    assert!(crate::validate(&BTreeMap::new(), Some(&config)).is_err());
}

#[tokio::test]
async fn written_headers_names_every_inserted_header_and_all_are_sensitive() {
    let hmac = SigningConfig::HmacSha256 {
        key: ValueSource::Secret {
            secret: "key".into(),
            prefix: String::new(),
        },
        header: "x-signature".into(),
        prefix: "sig=".into(),
    };
    let aws = SigningConfig::AwsSigv4 {
        region: "us-east-1".into(),
        service: "s3".into(),
        access_key: ValueSource::Secret {
            secret: "key".into(),
            prefix: String::new(),
        },
        secret_key: ValueSource::Secret {
            secret: "aws".into(),
            prefix: String::new(),
        },
        session_token: Some(ValueSource::Secret {
            secret: "key".into(),
            prefix: String::new(),
        }),
    };
    let injections = BTreeMap::from([("X-Api-Key".to_owned(), ValueSource::Literal("k".into()))]);
    for signing in [None, Some(&hmac), Some(&aws)] {
        let mut headers = http::HeaderMap::new();
        headers.insert("x-trace", "keep".parse().unwrap());
        apply(
            &Secrets,
            &injections,
            signing,
            "GET",
            "https://example.com/allowed?limit=1",
            &mut headers,
            b"",
        )
        .await
        .unwrap();
        let expected = written_headers(signing);
        for (name, value) in &headers {
            if name == "x-trace" {
                assert!(!value.is_sensitive());
                continue;
            }
            assert!(value.is_sensitive(), "{name} must be sensitive");
            assert!(
                name == "x-api-key" || expected.contains(name),
                "{name} is not in written_headers"
            );
        }
        for name in &expected {
            assert!(headers.contains_key(name), "{name} was not written");
        }
    }
    assert!(written_headers(None).is_empty());
}
