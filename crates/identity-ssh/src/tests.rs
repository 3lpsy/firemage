use crate::{AgentConnection, Policy, RequestDecision, TrustedHostKey, write_string};
use firemage_managed_identity_types::IdentityPurpose;
use signature::Signer;
use ssh_encoding::Encode;
use ssh_key::{Algorithm, PrivateKey};

fn fixture(strict: bool) -> (Policy, PrivateKey) {
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let host = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    (
        Policy {
            identity_id: "00000000-0000-4000-8000-000000000001".into(),
            binding_id: "00000000-0000-4000-8000-000000000002".into(),
            purpose: IdentityPurpose::SshAuth,
            key: key.public_key().to_bytes().unwrap(),
            certificate: None,
            require_host_bound: strict,
            host: "forge.example.test".into(),
            users: vec!["git".into()],
            hosts: vec![TrustedHostKey {
                key: host.public_key().to_bytes().unwrap(),
                is_ca: false,
            }],
        },
        host,
    )
}
fn session(host: &PrivateKey, id: &[u8], forwarding: bool) -> Vec<u8> {
    let signature: ssh_key::Signature = host.try_sign(id).unwrap();
    let mut encoded = Vec::new();
    signature.encode(&mut encoded).unwrap();
    let mut message = vec![27];
    for value in [
        b"session-bind@openssh.com".as_slice(),
        host.public_key().to_bytes().unwrap().as_slice(),
        id,
        encoded.as_slice(),
    ] {
        write_string(&mut message, value);
    }
    message.push(u8::from(forwarding));
    message
}
fn authentication(policy: &Policy, id: &[u8], user: &str, bound: bool) -> Vec<u8> {
    let mut data = Vec::new();
    write_string(&mut data, id);
    data.push(50);
    write_string(&mut data, user.as_bytes());
    write_string(&mut data, b"ssh-connection");
    write_string(
        &mut data,
        if bound {
            b"publickey-hostbound-v00@openssh.com"
        } else {
            b"publickey"
        },
    );
    data.push(1);
    write_string(&mut data, b"ssh-ed25519");
    write_string(&mut data, &policy.key);
    if bound {
        write_string(&mut data, &policy.hosts[0].key);
    }
    sign(policy, &data)
}
fn sign(policy: &Policy, data: &[u8]) -> Vec<u8> {
    let mut message = vec![13];
    write_string(&mut message, &policy.key);
    write_string(&mut message, data);
    message.extend(0u32.to_be_bytes());
    message
}
#[test]
fn strict_auth_requires_verified_host_session_and_permitted_user() {
    let (policy, host) = fixture(true);
    policy.validate().unwrap();
    let id = [1u8; 32];
    let mut connection = AgentConnection::new(policy.clone()).unwrap();
    assert!(
        connection
            .authorize(&authentication(&policy, &id, "git", true), 1)
            .is_err()
    );
    connection
        .authorize(&session(&host, &id, false), 1)
        .unwrap();
    let RequestDecision::Sign(details) = connection
        .authorize(&authentication(&policy, &id, "git", true), 1)
        .unwrap()
    else {
        panic!()
    };
    assert!(details.destination_verified);
    assert!(
        connection
            .authorize(&authentication(&policy, &id, "root", true), 1)
            .is_err()
    );
    assert!(
        connection
            .authorize(&authentication(&policy, &id, "git", false), 1)
            .is_err()
    );
    assert!(
        connection
            .authorize(&authentication(&policy, &[2; 32], "git", true), 1)
            .is_err()
    );
    assert!(
        connection
            .authorize(&session(&host, &id, false), 1)
            .is_err()
    );
}
#[test]
fn explicit_opt_out_preserves_username_key_and_payload_checks() {
    let (policy, _) = fixture(false);
    let mut connection = AgentConnection::new(policy.clone()).unwrap();
    let message = authentication(&policy, &[3; 32], "git", false);
    let RequestDecision::Sign(details) = connection.authorize(&message, 1).unwrap() else {
        panic!()
    };
    assert!(!details.destination_verified);
    assert!(
        connection
            .authorize(&authentication(&policy, &[3; 32], "root", false), 1)
            .is_err()
    );
    assert!(
        connection
            .authorize(&sign(&policy, b"arbitrary data"), 1)
            .is_err()
    );
    let mut trailing = message;
    trailing.push(0);
    assert!(connection.authorize(&trailing, 1).is_err());
    for opcode in [17, 18, 19, 20, 22, 23, 24, 25, 26] {
        assert!(connection.authorize(&[opcode], 1).is_err());
    }
}
#[test]
fn host_binding_rejects_forgery_unknown_keys_and_forwarding() {
    let (policy, host) = fixture(true);
    let id = [4u8; 32];
    let (_, other) = fixture(true);
    for message in [session(&other, &id, false), session(&host, &id, true)] {
        assert!(
            AgentConnection::new(policy.clone())
                .unwrap()
                .authorize(&message, 1)
                .is_err()
        );
    }
    let mut forged = session(&host, &id, false);
    let last = forged.len() - 2;
    forged[last] ^= 1;
    assert!(
        AgentConnection::new(policy.clone())
            .unwrap()
            .authorize(&forged, 1)
            .is_err()
    );
}
#[test]
fn git_binding_only_signs_git_namespace_digests() {
    let (mut policy, _) = fixture(false);
    policy.purpose = IdentityPurpose::GitSigning;
    policy.users.clear();
    policy.hosts.clear();
    policy.validate().unwrap();
    for namespace in ["git", "file", "ssh"] {
        let mut data = b"SSHSIG".to_vec();
        write_string(&mut data, namespace.as_bytes());
        write_string(&mut data, b"");
        write_string(&mut data, b"sha512");
        write_string(&mut data, &[9; 64]);
        assert_eq!(
            AgentConnection::new(policy.clone())
                .unwrap()
                .authorize(&sign(&policy, &data), 1)
                .is_ok(),
            namespace == "git"
        );
    }
    assert!(
        AgentConnection::new(policy.clone())
            .unwrap()
            .authorize(&authentication(&policy, &[1; 32], "git", false), 1)
            .is_err()
    );
}

async fn real_agent(
    directory: &std::path::Path,
) -> (
    firemage_worker_sandbox::WorkerProcess,
    tokio::net::UnixStream,
) {
    use std::process::{Command, Stdio};
    let socket = directory.join("agent.sock");
    let child = Command::new("/usr/bin/ssh-agent")
        .args(["-D", "-a"])
        .arg(&socket)
        .args(["-P", ""])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let guard = firemage_worker_sandbox::WorkerProcess { child, relay: None };
    let stream = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(stream) = tokio::net::UnixStream::connect(&socket).await {
                break stream;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    (guard, stream)
}
#[tokio::test]
async fn native_openssh_backend_enforces_destination_constraints_and_certificate_only_keys() {
    let directory = tempfile::tempdir().unwrap();
    let (_agent, mut stream) = real_agent(directory.path()).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let ca = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let (mut policy, host) = fixture(true);
    policy.key = key.public_key().to_bytes().unwrap();
    let mut certificate = ssh_key::certificate::Builder::new(
        vec![2; 32],
        key.public_key().clone(),
        now - 1,
        now + 600,
    )
    .unwrap();
    certificate.valid_principal("git").unwrap();
    let certificate = certificate.sign(&ca).unwrap();
    policy.key = certificate.to_bytes().unwrap();
    policy.certificate = Some(firemage_managed_identity_types::CertificateInfo {
        kind: "ssh_user".into(),
        subject: "".into(),
        issuer: "".into(),
        serial: "0".into(),
        valid_after: (now - 1) as i64,
        valid_before: (now + 600) as i64,
        principals: vec!["git".into()],
        critical_options: vec![],
    });
    let load = crate::KeyLoad {
        private_key: key
            .to_openssh(ssh_key::LineEnding::LF)
            .unwrap()
            .to_string()
            .into(),
        policies: vec![policy.clone()],
    };
    crate::backend::load(&mut stream, &load).await.unwrap();
    let identities = crate::backend::exchange(&mut stream, &[11]).await.unwrap();
    let mut reader = crate::Reader::new(&identities).unwrap();
    assert_eq!(reader.byte().unwrap(), 12);
    assert_eq!(reader.number().unwrap(), 1);
    assert_eq!(reader.string().unwrap(), policy.key);
    assert_eq!(
        crate::backend::exchange(&mut stream, &session(&host, &[5; 32], false))
            .await
            .unwrap(),
        [6]
    );
    let mut data = Vec::new();
    write_string(&mut data, &[5; 32]);
    data.push(50);
    for value in [
        b"git".as_slice(),
        b"ssh-connection",
        b"publickey-hostbound-v00@openssh.com",
    ] {
        write_string(&mut data, value);
    }
    data.push(1);
    write_string(&mut data, b"ssh-ed25519-cert-v01@openssh.com");
    write_string(&mut data, &policy.key);
    write_string(&mut data, &policy.hosts[0].key);
    let message = sign(&policy, &data);
    let mut connection = AgentConnection::new(policy.clone()).unwrap();
    connection
        .authorize(&session(&host, &[5; 32], false), now as i64)
        .unwrap();
    connection.authorize(&message, now as i64).unwrap();
    let signature = crate::backend::exchange(&mut stream, &message)
        .await
        .unwrap();
    assert_eq!(signature[0], 14);
    let mut raw = policy.clone();
    raw.key = key.public_key().to_bytes().unwrap();
    assert_eq!(
        crate::backend::exchange(&mut stream, &sign(&raw, &data))
            .await
            .unwrap(),
        [5]
    );
}
#[tokio::test]
async fn openssh_git_signatures_verify_without_exporting_private_key() {
    use signature::Verifier;
    use ssh_encoding::Decode;
    let directory = tempfile::tempdir().unwrap();
    let (_agent, mut stream) = real_agent(directory.path()).await;
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let (mut policy, _) = fixture(false);
    policy.purpose = IdentityPurpose::GitSigning;
    policy.users.clear();
    policy.hosts.clear();
    policy.key = key.public_key().to_bytes().unwrap();
    let load = crate::KeyLoad {
        private_key: key
            .to_openssh(ssh_key::LineEnding::LF)
            .unwrap()
            .to_string()
            .into(),
        policies: vec![policy.clone()],
    };
    crate::backend::load(&mut stream, &load).await.unwrap();
    let mut data = b"SSHSIG".to_vec();
    write_string(&mut data, b"git");
    write_string(&mut data, b"");
    write_string(&mut data, b"sha512");
    write_string(&mut data, &[7; 64]);
    let message = sign(&policy, &data);
    AgentConnection::new(policy)
        .unwrap()
        .authorize(&message, 1)
        .unwrap();
    let response = crate::backend::exchange(&mut stream, &message)
        .await
        .unwrap();
    let mut reader = crate::Reader::new(&response).unwrap();
    assert_eq!(reader.byte().unwrap(), 14);
    let mut signature_bytes = reader.string().unwrap();
    let signature = ssh_key::Signature::decode(&mut signature_bytes).unwrap();
    reader.ensure_end().unwrap();
    key.public_key()
        .key_data()
        .verify(&data, &signature)
        .unwrap();
}

#[test]
fn host_ca_accepts_only_current_certificates_for_the_configured_host() {
    let (mut policy, host) = fixture(true);
    let ca = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let other = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    policy.hosts = vec![TrustedHostKey {
        key: ca.public_key().to_bytes().unwrap(),
        is_ca: true,
    }];
    let cert = |principal: &str, after: u64, before: u64, signer: &PrivateKey| {
        let mut builder = ssh_key::certificate::Builder::new(
            vec![7; 32],
            host.public_key().clone(),
            after,
            before,
        )
        .unwrap();
        builder
            .cert_type(ssh_key::certificate::CertType::Host)
            .unwrap();
        builder.valid_principal(principal).unwrap();
        builder.sign(signer).unwrap().to_bytes().unwrap()
    };
    assert!(
        policy
            .ensure_host(&cert("forge.example.test", 1, 100, &ca), 50)
            .is_ok()
    );
    for bytes in [
        cert("other.example.test", 1, 100, &ca),
        cert("forge.example.test", 1, 40, &ca),
        cert("forge.example.test", 60, 100, &ca),
        cert("forge.example.test", 1, 100, &other),
    ] {
        assert!(policy.ensure_host(&bytes, 50).is_err());
    }
    assert!(
        policy
            .ensure_host(&host.public_key().to_bytes().unwrap(), 50)
            .is_err()
    );
    assert!(ssh_key::Signature::new(ssh_key::Algorithm::Rsa { hash: None }, vec![0; 256]).is_err());
}
