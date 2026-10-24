use super::*;
use openssl::{
    asn1::Asn1Time,
    ec::{EcGroup, EcKey},
    hash::MessageDigest,
    nid::Nid,
    pkey::{PKey, Private},
    x509::{X509, X509NameBuilder},
};

thread_local! {
    pub(super) static NOW: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}
struct Clock;
impl Drop for Clock {
    fn drop(&mut self) {
        NOW.set(None);
    }
}

fn certificate(key: &PKey<Private>, before: i64) -> X509 {
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", "fixture").unwrap();
    let name = name.build();
    let mut cert = X509::builder().unwrap();
    cert.set_version(2).unwrap();
    cert.set_subject_name(&name).unwrap();
    cert.set_issuer_name(&name).unwrap();
    cert.set_pubkey(key).unwrap();
    cert.set_not_before(Asn1Time::from_unix(900).unwrap().as_ref())
        .unwrap();
    cert.set_not_after(Asn1Time::from_unix(before).unwrap().as_ref())
        .unwrap();
    cert.sign(key, MessageDigest::sha256()).unwrap();
    cert.build()
}

fn key_load(key: &PKey<Private>) -> KeyLoad {
    KeyLoad {
        private_key_pem: String::from_utf8(key.private_key_to_pem_pkcs8().unwrap())
            .unwrap()
            .into(),
        certificate_pem: String::from_utf8(certificate(key, 1100).to_pem().unwrap()).unwrap(),
        targets: vec![Target {
            id: "a".repeat(64),
            origin: "https://localhost:443/".into(),
            roots_mode: firemage_managed_identity_types::TlsRootsMode::ProvidedOnly,
            roots_pem: String::from_utf8(certificate(key, 1100).to_pem().unwrap()).unwrap(),
        }],
    }
}

#[test]
fn tls_identity_loads_pkcs1_pkcs8_and_sec1_pem_with_mixed_sections() {
    let _clock = Clock;
    NOW.set(Some(1000));
    let rsa = PKey::from_rsa(openssl::rsa::Rsa::generate(2048).unwrap()).unwrap();
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let ec = PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap();
    for (key, pem) in [
        (&rsa, rsa.rsa().unwrap().private_key_to_pem().unwrap()),
        (&rsa, rsa.private_key_to_pem_pkcs8().unwrap()),
        (&ec, ec.ec_key().unwrap().private_key_to_pem().unwrap()),
        (&ec, ec.private_key_to_pem_pkcs8().unwrap()),
    ] {
        let mut input = key_load(key);
        input.private_key_pem = format!(
            "{}{}",
            input.certificate_pem,
            String::from_utf8(pem).unwrap()
        )
        .replace('\n', "\r\n")
        .into();
        let identity = Identity::parse(&input, &input.certificate_pem).unwrap();
        identity.configuration(&input.targets[0]).unwrap();
        assert!(identity.certified.keys_match().is_ok());
    }
}

#[test]
fn tls_identity_rejects_missing_malformed_or_mismatched_pem() {
    let _clock = Clock;
    NOW.set(Some(1000));
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let key = PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap();
    let mut input = key_load(&key);
    let other = PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap();
    for pem in [
        input.certificate_pem.clone(),
        "-----BEGIN PRIVATE KEY-----\n!invalid!\n-----END PRIVATE KEY-----\n".into(),
        String::from_utf8(other.private_key_to_pem_pkcs8().unwrap()).unwrap(),
    ] {
        input.private_key_pem = pem.into();
        assert!(Identity::parse(&input, "").is_err());
    }
    let mut input = key_load(&key);
    let malformed = "-----BEGIN CERTIFICATE-----\n!invalid!\n-----END CERTIFICATE-----\n";
    assert!(Identity::parse(&input, malformed).is_err());
    for pem in [
        input.private_key_pem.expose().to_string(),
        malformed.into(),
        format!("{}{malformed}", input.certificate_pem),
        input.certificate_pem.repeat(33),
    ] {
        input.certificate_pem = pem;
        assert!(Identity::parse(&input, "").is_err());
    }
}

#[test]
fn a_signer_selected_before_chain_expiry_cannot_sign_at_the_boundary() {
    let _clock = Clock;
    NOW.set(Some(1000));
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let key = PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap();
    let leaf = certificate(&key, 1100);
    let issuer = certificate(&key, 1050);
    let chain = [leaf.to_pem().unwrap(), issuer.to_pem().unwrap()].concat();
    let identity = Identity::parse(
        &KeyLoad {
            private_key_pem: String::from_utf8(key.private_key_to_pem_pkcs8().unwrap())
                .unwrap()
                .into(),
            certificate_pem: String::from_utf8(chain).unwrap(),
            targets: vec![Target {
                id: "a".repeat(64),
                origin: "https://localhost:443/".into(),
                roots_mode: firemage_managed_identity_types::TlsRootsMode::ProvidedOnly,
                roots_pem: String::from_utf8(issuer.to_pem().unwrap()).unwrap(),
            }],
        },
        "",
    )
    .unwrap();
    assert_eq!(
        identity.validity.before, 1050,
        "issuer expiry must constrain the leaf"
    );
    let proof = Arc::new(Proof::default());
    let signing = Arc::new(ObservedKey {
        validity: identity.validity,
        key: identity.certified.key.clone(),
        proof: proof.clone(),
    });
    let resolver = Resolver {
        key: Arc::new(CertifiedKey::new(identity.certified.cert.clone(), signing)),
        proof: proof.clone(),
    };
    let schemes = [rustls::SignatureScheme::ECDSA_NISTP256_SHA256];
    let selected = resolver.resolve(&[], &schemes).unwrap();
    let signer = selected.key.choose_scheme(&schemes).unwrap();
    NOW.set(Some(1049));
    assert!(!signer.sign(b"before expiry").unwrap().is_empty());
    proof.signed.store(false, Ordering::Release);
    NOW.set(Some(1050));
    assert!(signer.sign(b"at expiry").is_err());
    assert!(
        !proof.is_authenticated(),
        "failed signing must not claim certificate presentation"
    );
    assert!(selected.key.choose_scheme(&schemes).is_none());
    assert!(resolver.resolve(&[], &schemes).is_none());
}
