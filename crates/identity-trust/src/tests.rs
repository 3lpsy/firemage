use crate::validate_trust;
use firemage_managed_identity_types::{SshTrustMode, TrustConfiguration};
#[test]
fn ssh_trust_matches_endpoint_and_rejects_wildcards_or_revocation() {
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let public = key.public_key().to_openssh().unwrap();
    let configuration = TrustConfiguration::Ssh {
        connection: None,
        host: "forge.example.test".into(),
        port: 2222,
        mode: SshTrustMode::Preapproved,
        upstream_proxy_id: None,
    };
    let valid = format!("@cert-authority [forge.example.test]:2222 {public}\n");
    let parsed = validate_trust(&configuration, valid.as_bytes()).unwrap();
    assert!(parsed.ssh_keys[0].is_ca);
    for endpoint in [
        "forge.example.test",
        "*.example.test",
        "[other.example.test]:2222",
        "|1|hash|hash",
    ] {
        assert!(validate_trust(&configuration, format!("{endpoint} {public}").as_bytes()).is_err());
    }
    assert!(
        validate_trust(
            &configuration,
            format!("@revoked [forge.example.test]:2222 {public}").as_bytes()
        )
        .is_err()
    );
}

#[test]
fn hashed_known_hosts_only_matches_its_exact_endpoint() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let public = key.public_key().to_openssh().unwrap();
    let salt = [7; 20];
    let hmac = openssl::pkey::PKey::hmac(&salt).unwrap();
    let mut signer =
        openssl::sign::Signer::new(openssl::hash::MessageDigest::sha1(), &hmac).unwrap();
    let hash = signer
        .sign_oneshot_to_vec(b"[forge.example.test]:2222")
        .unwrap();
    let material = format!(
        "|1|{}|{} {public}",
        STANDARD.encode(salt),
        STANDARD.encode(hash)
    );
    let mut configuration = TrustConfiguration::Ssh {
        connection: None,
        host: "forge.example.test".into(),
        port: 2222,
        mode: SshTrustMode::Preapproved,
        upstream_proxy_id: None,
    };
    let result = validate_trust(&configuration, material.as_bytes()).unwrap();
    assert_eq!(
        String::from_utf8(result.canonical).unwrap(),
        format!("[forge.example.test]:2222 {public}\n")
    );
    if let TrustConfiguration::Ssh { host, .. } = &mut configuration {
        *host = host.to_ascii_uppercase();
    }
    assert_eq!(
        validate_trust(&configuration, material.as_bytes())
            .unwrap()
            .canonical,
        format!("[forge.example.test]:2222 {public}\n").as_bytes()
    );
    if let TrustConfiguration::Ssh { port, .. } = &mut configuration {
        *port = 22;
    }
    assert!(validate_trust(&configuration, material.as_bytes()).is_err());
}

#[test]
fn ssh_trust_canonicalizes_dns_case_without_accepting_other_endpoints() {
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let public = key.public_key().to_openssh().unwrap();
    for host in ["FORGE.EXAMPLE.TEST", "forge.example.test"] {
        for (port, lower, upper) in [
            (22, "forge.example.test", "FORGE.EXAMPLE.TEST"),
            (
                2222,
                "[forge.example.test]:2222",
                "[FORGE.EXAMPLE.TEST]:2222",
            ),
        ] {
            let configuration = TrustConfiguration::Ssh {
                connection: None,
                host: host.into(),
                port,
                mode: SshTrustMode::Preapproved,
                upstream_proxy_id: None,
            };
            for name in [lower, upper] {
                let material = format!("@cert-authority {name} {public}\n");
                assert_eq!(
                    validate_trust(&configuration, material.as_bytes())
                        .unwrap()
                        .canonical,
                    format!("@cert-authority {lower} {public}\n").as_bytes()
                );
            }
            for name in [
                "other.example.test",
                "*.example.test",
                "[other.example.test]:2222",
            ] {
                assert!(
                    validate_trust(&configuration, format!("{name} {public}\n").as_bytes())
                        .is_err()
                );
            }
        }
    }
}

#[test]
fn ipv6_known_hosts_use_the_ssh_endpoint_syntax() {
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let public = key.public_key().to_openssh().unwrap();
    for (port, endpoint) in [(22, "2001:db8::1"), (2222, "[2001:db8::1]:2222")] {
        let configuration = TrustConfiguration::Ssh {
            connection: None,
            host: "[2001:db8::1]".into(),
            port,
            mode: SshTrustMode::Preapproved,
            upstream_proxy_id: None,
        };
        let text = format!("{endpoint} {public}\n");
        assert_eq!(
            validate_trust(&configuration, text.as_bytes())
                .unwrap()
                .canonical,
            text.as_bytes()
        );
        assert!(
            validate_trust(
                &configuration,
                format!("[2001:db8::2]:{port} {public}").as_bytes()
            )
            .is_err()
        );
    }
}

mod probe;
