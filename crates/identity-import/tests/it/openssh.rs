use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_identity_import::{ImportRequest, import_material};
use firemage_managed_identity_types::{IdentityPurpose, UnlockMode};
use ssh_key::{Algorithm, LineEnding, PrivateKey};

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

fn rewrap(pem: &str, width: usize) -> String {
    let body: String = pem.lines().filter(|line| !line.starts_with('-')).collect();
    let lines: Vec<_> = body
        .as_bytes()
        .chunks(width)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    format!(
        "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n",
        lines.join("\n")
    )
}

#[test]
fn openssh_import_accepts_equivalent_pem_formatting() {
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let pem = key.to_openssh(LineEnding::LF).unwrap();
    let pem = pem.as_str();
    let expected = key.public_key().to_openssh().unwrap();
    let variants = [
        ("canonical", pem.to_string()),
        ("no final newline", pem.trim_end().to_string()),
        ("extra final newline", format!("{pem}\n")),
        ("surrounding whitespace", format!(" \t\r\n{pem} \t\r\n")),
        ("CRLF", pem.replace('\n', "\r\n")),
        ("64 columns", rewrap(pem, 64)),
        ("unwrapped", rewrap(pem, usize::MAX)),
    ];
    let mut failures = Vec::new();
    for (name, bytes) in variants {
        match import_material(&request(bytes.as_bytes())) {
            Ok(imported) => assert_eq!(imported.public_key, expected, "{name}"),
            Err(error) => failures.push(format!("{name}: {error}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn openssh_import_accepts_rewrapped_encryption_and_checks_passphrase() {
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let encrypted = key
        .encrypt(&mut rand::rngs::OsRng, "import-password")
        .unwrap()
        .to_openssh(LineEnding::LF)
        .unwrap();
    let pem = format!("{}\n", rewrap(&encrypted, 64));
    let mut input = request(pem.as_bytes());
    input.passphrase = "import-password".to_owned().into();
    input.unlock_mode = UnlockMode::Manual;
    let imported = import_material(&input).unwrap();
    assert!(imported.encrypted);
    assert_eq!(imported.public_key, key.public_key().to_openssh().unwrap());
    input.passphrase = "wrong".to_owned().into();
    let error = import_material(&input).unwrap_err().to_string();
    assert!(error.contains("passphrase"));
    assert!(!error.contains("import-password"));
    assert!(!error.contains("wrong"));
}

#[test]
fn openssh_import_rejects_malformed_or_multiple_keys() {
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let pem = key.to_openssh(LineEnding::LF).unwrap();
    let pem = pem.as_str();
    let mut trailing = key.to_bytes().unwrap();
    trailing.push(0);
    let variants = [
        format!("{pem}{pem}"),
        format!("{pem}-----END OPENSSH PRIVATE KEY-----\n"),
        pem.replace("-----END OPENSSH PRIVATE KEY-----", ""),
        pem.replace("-----END OPENSSH PRIVATE KEY-----", "-----END PRIVATE KEY-----"),
        pem.replacen('\n', "\n!not-base64!\n", 1),
        pem.replacen('\n', "\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-256-CBC,00\n", 1),
        "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAA==\n-----END OPENSSH PRIVATE KEY-----\n".into(),
        format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", STANDARD.encode(&trailing)),
    ];
    for (index, bytes) in variants.iter().enumerate() {
        assert!(
            import_material(&request(bytes.as_bytes())).is_err(),
            "case {index}"
        );
    }
}

#[test]
fn openssh_import_errors_do_not_echo_private_material() {
    let marker = "PRIVATE-KEY-MATERIAL-MARKER";
    for body in [marker.to_owned(), STANDARD.encode(marker)] {
        let pem = format!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n{body}\n-----END OPENSSH PRIVATE KEY-----\n"
        );
        let mut input = request(pem.as_bytes());
        input.passphrase = "PRIVATE-PASSPHRASE-MARKER".to_owned().into();
        let error = format!("{:#}", import_material(&input).unwrap_err());
        assert!(error.contains("OpenSSH private key"));
        assert!(!error.contains(marker));
        assert!(!error.contains(&body));
        assert!(!error.contains("PRIVATE-PASSPHRASE-MARKER"));
    }
}
