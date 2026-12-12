use crate::{ImportRequest, import_material};
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_managed_identity_types::{IdentityPurpose, KeyAlgorithm, UnlockMode};
use openssl::{
    asn1::Asn1Time,
    hash::MessageDigest,
    pkey::{PKey, Private},
    x509::{
        X509, X509NameBuilder,
        extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage},
    },
};

fn request(bytes: &[u8]) -> ImportRequest {
    ImportRequest {
        replace_certificate: false,
        purpose: IdentityPurpose::SshAuth,
        unlock_mode: UnlockMode::Managed,
        private_key_base64: Some(STANDARD.encode(bytes).into()),
        passphrase: String::new().into(),
        certificate_base64: None,
        generate: None,
        csr_subject: None,
    }
}
fn certificate(key: &PKey<Private>) -> X509 {
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", "generated-client").unwrap();
    let name = name.build();
    let mut cert = X509::builder().unwrap();
    cert.set_version(2).unwrap();
    let serial = openssl::bn::BigNum::from_u32(1)
        .unwrap()
        .to_asn1_integer()
        .unwrap();
    cert.set_serial_number(&serial).unwrap();
    cert.set_subject_name(&name).unwrap();
    cert.set_issuer_name(&name).unwrap();
    cert.set_pubkey(key).unwrap();
    cert.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    cert.set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    cert.append_extension(BasicConstraints::new().critical().build().unwrap())
        .unwrap();
    cert.append_extension(KeyUsage::new().digital_signature().build().unwrap())
        .unwrap();
    cert.append_extension(ExtendedKeyUsage::new().client_auth().build().unwrap())
        .unwrap();
    cert.sign(
        key,
        if key.id() == openssl::pkey::Id::ED25519 {
            MessageDigest::null()
        } else {
            MessageDigest::sha256()
        },
    )
    .unwrap();
    cert.build()
}
#[test]
fn imports_pem_der_and_protected_pkcs8_without_exposing_material() {
    let key = PKey::generate_ed25519().unwrap();
    for bytes in [
        key.private_key_to_pem_pkcs8().unwrap(),
        key.private_key_to_pkcs8().unwrap(),
    ] {
        let result = import_material(&request(&bytes)).unwrap();
        assert_eq!(result.algorithm, "ssh-ed25519");
        assert!(!result.encrypted);
        assert!(!format!("{result:?}").contains(result.canonical_key_base64.expose()));
    }
    let protected = key
        .private_key_to_pem_pkcs8_passphrase(
            openssl::symm::Cipher::aes_256_cbc(),
            b"import-password",
        )
        .unwrap();
    let mut input = request(&protected);
    input.passphrase = "import-password".to_owned().into();
    input.unlock_mode = UnlockMode::Manual;
    assert!(import_material(&input).unwrap().encrypted);
    input.passphrase = "wrong".to_owned().into();
    let error = import_material(&input).unwrap_err().to_string();
    assert!(error.contains("passphrase"));
    assert!(!error.contains("import-password"));
}
#[test]
fn imports_encrypted_openssh_and_rejects_unencrypted_manual_mode() {
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let plain = key.to_openssh(ssh_key::LineEnding::LF).unwrap();
    let mut input = request(plain.as_bytes());
    input.unlock_mode = UnlockMode::Manual;
    assert!(
        import_material(&input)
            .unwrap_err()
            .to_string()
            .contains("manual unlocking")
    );
    let encrypted = key
        .encrypt(&mut rand::rngs::OsRng, "password")
        .unwrap()
        .to_openssh(ssh_key::LineEnding::LF)
        .unwrap();
    let mut input = request(encrypted.as_bytes());
    input.passphrase = "password".to_owned().into();
    input.unlock_mode = UnlockMode::Manual;
    let imported = import_material(&input).unwrap();
    assert!(imported.encrypted);
    assert_eq!(imported.public_key, key.public_key().to_openssh().unwrap());
}
#[test]
fn pkcs1_and_sec1_are_normalized_and_small_rsa_is_rejected() {
    let rsa = openssl::rsa::Rsa::generate(2048).unwrap();
    assert_eq!(
        import_material(&request(&rsa.private_key_to_pem().unwrap()))
            .unwrap()
            .algorithm,
        "ssh-rsa"
    );
    let small = openssl::rsa::Rsa::generate(1024).unwrap();
    assert!(import_material(&request(&small.private_key_to_pem().unwrap())).is_err());
    let group = openssl::ec::EcGroup::from_curve_name(openssl::nid::Nid::X9_62_PRIME256V1).unwrap();
    let ec = openssl::ec::EcKey::generate(&group).unwrap();
    assert_eq!(
        import_material(&request(&ec.private_key_to_pem().unwrap()))
            .unwrap()
            .algorithm,
        "ecdsa-sha2-nistp256"
    );
}
#[test]
fn tls_key_and_certificate_match_and_pfx_import_is_bounded() {
    let key = PKey::generate_ed25519().unwrap();
    let cert = certificate(&key);
    let mut input = request(&key.private_key_to_pem_pkcs8().unwrap());
    input.purpose = IdentityPurpose::HttpsClient;
    input.certificate_base64 = Some(STANDARD.encode(cert.to_pem().unwrap()));
    let result = import_material(&input).unwrap();
    assert_eq!(result.certificate.as_ref().unwrap().kind, "x509_client");
    let wrong = PKey::generate_ed25519().unwrap();
    input.certificate_base64 = Some(STANDARD.encode(certificate(&wrong).to_pem().unwrap()));
    assert!(
        import_material(&input)
            .unwrap_err()
            .to_string()
            .contains("does not match")
    );
    let mut builder = openssl::pkcs12::Pkcs12::builder();
    builder.name("client").pkey(&key).cert(&cert);
    let pfx = builder.build2("bundle-password").unwrap().to_der().unwrap();
    let mut input = request(&pfx);
    input.purpose = IdentityPurpose::HttpsClient;
    input.passphrase = "bundle-password".to_owned().into();
    assert!(import_material(&input).unwrap().certificate.is_some());
    input.passphrase = "wrong".to_owned().into();
    assert!(import_material(&input).is_err());
}
#[test]
fn tls_generation_returns_a_csr_and_no_client_certificate() {
    let input = ImportRequest {
        replace_certificate: false,
        purpose: IdentityPurpose::HttpsClient,
        unlock_mode: UnlockMode::Managed,
        private_key_base64: None,
        passphrase: String::new().into(),
        certificate_base64: None,
        generate: Some(KeyAlgorithm::EcdsaP256),
        csr_subject: Some("build-agent".into()),
    };
    let result = import_material(&input).unwrap();
    assert!(result.certificate.is_none());
    let csr =
        openssl::x509::X509Req::from_pem(result.public_csr.as_ref().unwrap().as_bytes()).unwrap();
    assert!(csr.verify(&csr.public_key().unwrap()).unwrap());
}
#[test]
fn oversized_and_ambiguous_private_inputs_are_rejected() {
    assert!(import_material(&request(&vec![0; 1024 * 1024 + 1])).is_err());
    let key = PKey::generate_ed25519()
        .unwrap()
        .private_key_to_pem_pkcs8()
        .unwrap();
    let mut doubled = key.clone();
    doubled.extend(key);
    assert!(
        import_material(&request(&doubled))
            .unwrap_err()
            .to_string()
            .contains("exactly one private key")
    );
}

fn der(tag: u8, bytes: &[u8]) -> Vec<u8> {
    let mut result = vec![tag];
    if bytes.len() < 128 {
        result.push(bytes.len() as u8);
    } else {
        result.extend([0x82, (bytes.len() >> 8) as u8, bytes.len() as u8]);
    }
    result.extend(bytes);
    result
}
fn sequence(parts: &[Vec<u8>]) -> Vec<u8> {
    der(0x30, &parts.concat())
}
#[test]
fn hostile_pbkdf2_work_is_rejected_before_decryption() {
    let pbkdf2 = der(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 12]);
    let prf = sequence(&[
        der(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 2, 9]),
        der(5, &[]),
    ]);
    let kdf = sequence(&[
        pbkdf2,
        sequence(&[der(4, &[1; 16]), der(2, &[0x7f, 0xff, 0xff, 0xff]), prf]),
    ]);
    let cipher = sequence(&[
        der(6, &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42]),
        der(4, &[0; 16]),
    ]);
    let algorithm = sequence(&[
        der(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13]),
        sequence(&[kdf, cipher]),
    ]);
    let container = sequence(&[algorithm, der(4, &[0; 16])]);
    assert!(
        crate::kdf::encrypted_pkcs8(&container, &mut crate::kdf::Budget::default())
            .unwrap_err()
            .to_string()
            .contains("600000")
    );
}
#[test]
fn pfx_pbmac1_cannot_hide_unbounded_nested_kdf_work() {
    let pbmac1 = sequence(&[
        der(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 14]),
        sequence(&[der(2, &[0x7f, 0xff, 0xff, 0xff])]),
    ]);
    let digest = sequence(&[pbmac1, der(4, &[0; 32])]);
    let mac = sequence(&[digest, der(4, &[0; 16]), der(2, &[1])]);
    let content = sequence(&[
        der(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1]),
        der(0xa0, &der(4, &sequence(&[]))),
    ]);
    let bundle = sequence(&[der(2, &[3]), content, mac]);
    assert!(
        crate::kdf::pkcs12(&bundle, b"password")
            .unwrap_err()
            .to_string()
            .contains("unsupported PFX integrity protection")
    );
}
#[test]
fn invalid_tls_rsa_private_components_cannot_match_by_public_key_alone() {
    use openssl::{bn::BigNum, rsa::Rsa};
    let good = Rsa::generate(2048).unwrap();
    let bad = Rsa::from_private_components(
        good.n().to_owned().unwrap(),
        good.e().to_owned().unwrap(),
        BigNum::from_u32(1).unwrap(),
        good.p().unwrap().to_owned().unwrap(),
        good.q().unwrap().to_owned().unwrap(),
        good.dmp1().unwrap().to_owned().unwrap(),
        good.dmq1().unwrap().to_owned().unwrap(),
        good.iqmp().unwrap().to_owned().unwrap(),
    )
    .unwrap();
    let original = PKey::from_rsa(good).unwrap();
    let mut input = request(&bad.private_key_to_pem().unwrap());
    input.purpose = IdentityPurpose::HttpsClient;
    input.certificate_base64 = Some(STANDARD.encode(certificate(&original).to_pem().unwrap()));
    assert!(
        import_material(&input)
            .unwrap_err()
            .to_string()
            .contains("RSA private components")
    );
}

fn issued_certificate(
    key: &PKey<Private>,
    issuer: Option<(&X509, &PKey<Private>)>,
    ca_path: Option<u32>,
    critical_unknown: bool,
) -> X509 {
    let mut builder = X509::builder().unwrap();
    builder.set_version(2).unwrap();
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text(
        "CN",
        if issuer.is_none() {
            "root"
        } else if ca_path.is_some() {
            "intermediate"
        } else {
            "leaf"
        },
    )
    .unwrap();
    let name = name.build();
    builder.set_subject_name(&name).unwrap();
    builder
        .set_issuer_name(issuer.map(|value| value.0.subject_name()).unwrap_or(&name))
        .unwrap();
    builder.set_pubkey(key).unwrap();
    builder
        .set_serial_number(
            &openssl::bn::BigNum::from_u32(if ca_path.is_some() { 2 } else { 3 })
                .unwrap()
                .to_asn1_integer()
                .unwrap(),
        )
        .unwrap();
    builder
        .set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    builder
        .set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    let constraints = if let Some(path) = ca_path {
        BasicConstraints::new()
            .critical()
            .ca()
            .pathlen(path)
            .build()
            .unwrap()
    } else {
        BasicConstraints::new().critical().build().unwrap()
    };
    builder.append_extension(constraints).unwrap();
    builder
        .append_extension(if ca_path.is_some() {
            KeyUsage::new().critical().key_cert_sign().build().unwrap()
        } else {
            KeyUsage::new()
                .critical()
                .digital_signature()
                .build()
                .unwrap()
        })
        .unwrap();
    if critical_unknown {
        builder
            .append_extension(
                openssl::x509::X509Extension::new_from_der(
                    &openssl::asn1::Asn1Object::from_str("1.2.3.4.5").unwrap(),
                    true,
                    &openssl::asn1::Asn1OctetString::new_from_bytes(&[5, 0]).unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
    }
    builder
        .sign(
            issuer.map(|value| value.1).unwrap_or(key),
            MessageDigest::null(),
        )
        .unwrap();
    builder.build()
}
#[test]
fn tls_chain_enforces_path_length_and_critical_extension_constraints() {
    let root_key = PKey::generate_ed25519().unwrap();
    let intermediate_key = PKey::generate_ed25519().unwrap();
    let leaf_key = PKey::generate_ed25519().unwrap();
    for path in [0, 1] {
        let root = issued_certificate(&root_key, None, Some(path), false);
        let intermediate =
            issued_certificate(&intermediate_key, Some((&root, &root_key)), Some(0), false);
        let leaf = issued_certificate(
            &leaf_key,
            Some((&intermediate, &intermediate_key)),
            None,
            false,
        );
        let mut input = request(&leaf_key.private_key_to_pem_pkcs8().unwrap());
        input.purpose = IdentityPurpose::HttpsClient;
        input.certificate_base64 = Some(
            STANDARD.encode(
                [
                    leaf.to_pem().unwrap(),
                    intermediate.to_pem().unwrap(),
                    root.to_pem().unwrap(),
                ]
                .concat(),
            ),
        );
        let imported = import_material(&input);
        if path == 0 {
            assert!(imported.unwrap_err().to_string().contains("path-length"));
        } else {
            assert!(imported.is_ok(), "{imported:?}");
        }
    }
    let root = issued_certificate(&root_key, None, Some(1), true);
    let leaf = issued_certificate(&leaf_key, Some((&root, &root_key)), None, false);
    let mut input = request(&leaf_key.private_key_to_pem_pkcs8().unwrap());
    input.purpose = IdentityPurpose::HttpsClient;
    input.certificate_base64 =
        Some(STANDARD.encode([leaf.to_pem().unwrap(), root.to_pem().unwrap()].concat()));
    assert!(
        import_material(&input)
            .unwrap_err()
            .to_string()
            .contains("critical")
    );
}
#[test]
fn legacy_pem_encryption_requires_valid_headers() {
    let key = openssl::rsa::Rsa::generate(2048).unwrap();
    let protected = key
        .private_key_to_pem_passphrase(openssl::symm::Cipher::aes_256_cbc(), b"password")
        .unwrap();
    let mut input = request(&protected);
    input.unlock_mode = UnlockMode::Manual;
    input.passphrase = "password".to_owned().into();
    assert!(import_material(&input).unwrap().encrypted);
    let fake = b"-----BEGIN RSA PRIVATE KEY-----\nENCRYPTEDAAA\n-----END RSA PRIVATE KEY-----\n";
    assert!(
        !crate::pem::decode(fake)
            .unwrap()
            .unwrap()
            .is_legacy_encrypted
    );
    let malformed = b"-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nAAAA\n-----END RSA PRIVATE KEY-----\n";
    assert!(crate::pem::decode(malformed).is_err());
}

#[test]
fn trickled_import_responses_cannot_extend_the_absolute_deadline() {
    use std::{
        io::Write,
        os::unix::net::UnixStream,
        sync::{Arc, atomic::AtomicBool},
        time::{Duration, Instant},
    };
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let thread = std::thread::spawn(move || {
        for _ in 0..20 {
            if writer.write_all(&[1]).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let started = Instant::now();
    let mut exchange = crate::exchange::Exchange::new(
        reader,
        started + Duration::from_millis(100),
        Arc::new(AtomicBool::new(false)),
    );
    assert!(exchange.read_exact(&mut [0; 20]).is_err());
    assert!(started.elapsed() < Duration::from_millis(300));
    drop(exchange);
    thread.join().unwrap();
}
#[test]
fn canceling_an_import_interrupts_a_silent_response() {
    use std::{
        os::unix::net::UnixStream,
        sync::{Arc, atomic::AtomicBool},
        time::{Duration, Instant},
    };
    let (reader, _writer) = UnixStream::pair().unwrap();
    let canceled = Arc::new(AtomicBool::new(false));
    let guard = crate::exchange::Cancellation(canceled.clone());
    let started = Instant::now();
    let thread = std::thread::spawn(move || {
        let mut exchange =
            crate::exchange::Exchange::new(reader, started + Duration::from_secs(30), canceled);
        exchange.read_exact(&mut [0; 4])
    });
    std::thread::sleep(Duration::from_millis(20));
    drop(guard);
    assert!(thread.join().unwrap().is_err());
    assert!(started.elapsed() < Duration::from_millis(500));
}

#[test]
fn openssh_rsa_rejects_a_corrupted_crt_inverse() {
    let key = PKey::from_rsa(openssl::rsa::Rsa::generate(2048).unwrap()).unwrap();
    let key = crate::conversion::openssh(&key).unwrap();
    let mut rsa = key.key_data().rsa().unwrap().clone();
    rsa.private.iqmp = ssh_key::Mpint::from_positive_bytes(&[1]).unwrap();
    let key = ssh_key::PrivateKey::new(ssh_key::private::KeypairData::Rsa(rsa), "").unwrap();
    let bytes = key.to_openssh(ssh_key::LineEnding::LF).unwrap();
    assert!(
        import_material(&request(bytes.as_bytes()))
            .unwrap_err()
            .to_string()
            .contains("RSA private components")
    );
}

#[test]
fn ssh_certificate_import_validates_kind_key_signature_and_constraints() {
    use ssh_key::{
        Algorithm, PrivateKey,
        certificate::{Builder, CertType},
    };
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let ca = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let private = key.to_openssh(ssh_key::LineEnding::LF).unwrap();
    for (kind, critical) in [
        (CertType::User, false),
        (CertType::Host, false),
        (CertType::User, true),
    ] {
        let mut builder = Builder::new(vec![1; 32], key.public_key().clone(), 1, 1000).unwrap();
        builder
            .cert_type(kind)
            .unwrap()
            .valid_principal("git")
            .unwrap();
        if critical {
            builder
                .critical_option("force-command", "git-upload-pack")
                .unwrap();
        }
        let cert = builder.sign(&ca).unwrap();
        let mut input = request(private.as_bytes());
        input.certificate_base64 = Some(STANDARD.encode(cert.to_openssh().unwrap()));
        let result = import_material(&input);
        assert_eq!(
            result.is_ok(),
            kind == CertType::User && !critical,
            "{result:?}"
        );
        if let Ok(result) = result {
            assert_eq!(result.certificate.as_ref().unwrap().principals, vec!["git"]);
            let wrong = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
            input.private_key_base64 = Some(
                STANDARD
                    .encode(
                        wrong
                            .to_openssh(ssh_key::LineEnding::LF)
                            .unwrap()
                            .as_bytes(),
                    )
                    .into(),
            );
            assert!(
                import_material(&input)
                    .unwrap_err()
                    .to_string()
                    .contains("match")
            );
            let mut bytes = cert.to_bytes().unwrap();
            let end = bytes.len() - 1;
            bytes[end] ^= 1;
            let malformed = ssh_key::Certificate::from_bytes(&bytes).unwrap();
            input.private_key_base64 = Some(STANDARD.encode(private.as_bytes()).into());
            input.certificate_base64 = Some(STANDARD.encode(malformed.to_openssh().unwrap()));
            assert!(
                import_material(&input)
                    .unwrap_err()
                    .to_string()
                    .contains("signature")
            );
        }
    }
}
#[test]
fn advertised_ecdsa_curves_have_purpose_specific_support() {
    for algorithm in [
        KeyAlgorithm::EcdsaP256,
        KeyAlgorithm::EcdsaP384,
        KeyAlgorithm::EcdsaP521,
    ] {
        let input = ImportRequest {
            replace_certificate: false,
            purpose: IdentityPurpose::SshAuth,
            unlock_mode: UnlockMode::Managed,
            private_key_base64: None,
            passphrase: String::new().into(),
            certificate_base64: None,
            generate: Some(algorithm),
            csr_subject: None,
        };
        assert!(
            import_material(&input)
                .unwrap()
                .algorithm
                .starts_with("ecdsa-")
        );
        let mut input = input;
        input.purpose = IdentityPurpose::HttpsClient;
        assert_eq!(
            import_material(&input).is_ok(),
            algorithm != KeyAlgorithm::EcdsaP521
        );
    }
}

// Wrap ssh-keygen with a synthetic /etc/passwd when the test UID has no host entry.
fn ssh_keygen_command(directory: &std::path::Path) -> std::process::Command {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata("/proc/self").unwrap();
    let (uid, gid) = (meta.uid(), meta.gid());
    let uid_text = uid.to_string();
    let has_passwd = std::fs::read_to_string("/etc/passwd").is_ok_and(|text| {
        text.lines()
            .any(|line| line.split(':').nth(2) == Some(uid_text.as_str()))
    });
    if has_passwd {
        return std::process::Command::new("ssh-keygen");
    }
    let passwd = directory.join("passwd");
    let group = directory.join("group");
    std::fs::write(
        &passwd,
        format!("root:x:0:0:root:/root:/bin/sh\ntest:x:{uid}:{gid}:test:/:/nonexistent\n"),
    )
    .unwrap();
    std::fs::write(&group, format!("root:x:0:\ntest:x:{gid}:\n")).unwrap();
    let mut command = std::process::Command::new("/usr/bin/bwrap");
    command
        .args([
            "--unshare-user",
            "--ro-bind",
            "/",
            "/",
            "--tmpfs",
            "/tmp",
            "--dev",
            "/dev",
        ])
        .arg("--bind")
        .arg(directory)
        .arg(directory)
        .arg("--ro-bind")
        .arg(&passwd)
        .arg("/etc/passwd")
        .arg("--ro-bind")
        .arg(&group)
        .arg("/etc/group")
        .args(["--", "ssh-keygen"]);
    command
}

#[test]
fn ecdsa_scalar_widths_preserve_keys_and_openssh_interoperability() {
    use openssl::{
        bn::{BigNum, BigNumContext},
        ec::{EcGroup, EcKey, EcPoint, PointConversionForm},
        nid::Nid,
    };
    use std::{fs, os::unix::fs::PermissionsExt};
    for (curve, high_bit) in [
        (Nid::X9_62_PRIME256V1, None),
        (Nid::SECP384R1, None),
        (Nid::SECP521R1, None),
        (Nid::X9_62_PRIME256V1, Some(246)),
        (Nid::SECP384R1, Some(374)),
        (Nid::SECP521R1, Some(518)),
        (Nid::X9_62_PRIME256V1, Some(255)),
        (Nid::SECP384R1, Some(383)),
    ] {
        let group = EcGroup::from_curve_name(curve).unwrap();
        let mut scalar = BigNum::from_u32(1).unwrap();
        if let Some(bit) = high_bit {
            scalar.set_bit(bit).unwrap();
        }
        let mut context = BigNumContext::new().unwrap();
        let mut point = EcPoint::new(&group).unwrap();
        point.mul_generator2(&group, &scalar, &mut context).unwrap();
        let key = EcKey::from_private_components(&group, &scalar, &point).unwrap();
        let imported = import_material(&request(&key.private_key_to_pem().unwrap())).unwrap();
        let normalized = zeroize::Zeroizing::new(
            STANDARD
                .decode(imported.canonical_key_base64.expose())
                .unwrap(),
        );
        let decoded = ssh_key::PrivateKey::from_openssh(&normalized).unwrap();
        assert_eq!(
            decoded.key_data().ecdsa().unwrap().public_key_bytes(),
            point
                .to_bytes(&group, PointConversionForm::UNCOMPRESSED, &mut context)
                .unwrap()
        );
        assert_eq!(
            import_material(&request(&normalized)).unwrap().public_key,
            imported.public_key
        );
        if high_bit.is_none() {
            // OpenSSH additionally rejects scalar values with at most half the curve's bits.
            continue;
        }
        let directory = tempfile::tempdir().unwrap();
        let private = directory.path().join("key");
        fs::write(&private, &normalized).unwrap();
        fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
        let public = ssh_keygen_command(directory.path())
            .args(["-y", "-f"])
            .arg(&private)
            .output()
            .unwrap();
        assert!(
            public.status.success(),
            "OpenSSH rejected EC curve {} (high bit {:?}): {}",
            curve.as_raw(),
            high_bit,
            String::from_utf8_lossy(&public.stderr)
        );
        assert_eq!(
            String::from_utf8(public.stdout).unwrap().trim(),
            imported.public_key
        );
        openssh_sign_and_verify(directory.path(), &imported.public_key);
    }
}

fn openssh_sign_and_verify(directory: &std::path::Path, public: &str) {
    use std::{fs, process::Stdio};
    fs::write(
        directory.join("payload"),
        b"credential fixture signing proof",
    )
    .unwrap();
    fs::write(
        directory.join("allowed"),
        format!("fixture@example.test {public}\n"),
    )
    .unwrap();
    for args in [
        vec!["-q", "-Y", "sign", "-f", "key", "-n", "git", "payload"],
        vec![
            "-q",
            "-Y",
            "verify",
            "-f",
            "allowed",
            "-I",
            "fixture@example.test",
            "-n",
            "git",
            "-s",
            "payload.sig",
        ],
    ] {
        let result = ssh_keygen_command(directory)
            .args(args)
            .current_dir(directory)
            .stdin(Stdio::from(
                fs::File::open(directory.join("payload")).unwrap(),
            ))
            .output()
            .unwrap();
        assert!(result.status.success(), "OpenSSH EC signature proof failed");
    }
}

#[test]
fn openssh_rewritten_short_ec_scalars_import_in_plain_and_protected_forms() {
    use openssl::{
        bn::{BigNum, BigNumContext},
        ec::{EcGroup, EcKey, EcPoint},
        nid::Nid,
    };
    use std::{fs, os::unix::fs::PermissionsExt};
    for (curve, bit) in [
        (Nid::X9_62_PRIME256V1, 246),
        (Nid::SECP384R1, 374),
        (Nid::SECP521R1, 518),
    ] {
        let group = EcGroup::from_curve_name(curve).unwrap();
        let mut scalar = BigNum::from_u32(1).unwrap();
        scalar.set_bit(bit).unwrap();
        let mut point = EcPoint::new(&group).unwrap();
        point
            .mul_generator2(&group, &scalar, &mut BigNumContext::new().unwrap())
            .unwrap();
        let key = EcKey::from_private_components(&group, &scalar, &point).unwrap();
        let imported = import_material(&request(&key.private_key_to_pem().unwrap())).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let private = directory.path().join("key");
        fs::write(
            &private,
            STANDARD
                .decode(imported.canonical_key_base64.expose())
                .unwrap(),
        )
        .unwrap();
        fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
        for password in ["", "test-passphrase"] {
            let result = ssh_keygen_command(directory.path())
                .args(["-q", "-p", "-a", "4", "-P", "", "-N", password, "-f"])
                .arg(&private)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "OpenSSH short-scalar rewrite failed"
            );
            let mut input = request(&fs::read(&private).unwrap());
            input.passphrase = password.to_owned().into();
            let actual = import_material(&input).unwrap();
            assert_eq!(actual.public_key, imported.public_key);
            assert_eq!(actual.encrypted, !password.is_empty());
        }
    }
}

#[test]
fn imported_ec_scalars_still_require_valid_range_and_matching_public_key() {
    use ssh_key::private::{EcdsaKeypair, EcdsaPrivateKey, KeypairData};
    fn private<const SIZE: usize>(outside_range: bool) -> EcdsaPrivateKey<SIZE> {
        use ssh_encoding::Decode;
        let value = if outside_range {
            [&[0][..], &vec![0xff; SIZE]].concat()
        } else {
            let mut value = vec![0; SIZE];
            value[SIZE - 1] = 1;
            value
        };
        let mut encoded = (value.len() as u32).to_be_bytes().to_vec();
        encoded.extend_from_slice(&value);
        EcdsaPrivateKey::decode(&mut encoded.as_slice()).unwrap()
    }
    for algorithm in [
        KeyAlgorithm::EcdsaP256,
        KeyAlgorithm::EcdsaP384,
        KeyAlgorithm::EcdsaP521,
    ] {
        let key =
            crate::conversion::openssh(&crate::conversion::generate(algorithm).unwrap()).unwrap();
        for outside_range in [false, true] {
            let pair = match key.key_data().ecdsa().unwrap() {
                EcdsaKeypair::NistP256 { public, .. } => EcdsaKeypair::NistP256 {
                    public: *public,
                    private: private(outside_range),
                },
                EcdsaKeypair::NistP384 { public, .. } => EcdsaKeypair::NistP384 {
                    public: *public,
                    private: private(outside_range),
                },
                EcdsaKeypair::NistP521 { public, .. } => EcdsaKeypair::NistP521 {
                    public: *public,
                    private: private(outside_range),
                },
            };
            let key = ssh_key::PrivateKey::new(KeypairData::Ecdsa(pair), "").unwrap();
            let encoded = key.to_openssh(ssh_key::LineEnding::LF).unwrap();
            assert!(import_material(&request(encoded.as_bytes())).is_err());
        }
    }
}
