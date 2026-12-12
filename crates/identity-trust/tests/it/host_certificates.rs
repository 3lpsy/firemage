use anyhow::Result;
use firemage_identity_ssh::{Policy, TrustedHostKey};
use russh::server;
use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

struct Server(Arc<AtomicUsize>);
impl server::Handler for Server {
    type Error = russh::Error;
    async fn auth_none(&mut self, _: &str) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
}
fn ed25519() -> ssh_key::PrivateKey {
    ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap()
}
fn policy(ca: &ssh_key::PrivateKey) -> Policy {
    Policy {
        binding_id: "11111111-1111-4111-8111-111111111111".into(),
        identity_id: "22222222-2222-4222-8222-222222222222".into(),
        purpose: firemage_managed_identity_types::IdentityPurpose::SshAuth,
        key: ca.public_key().to_bytes().unwrap(),
        certificate: None,
        require_host_bound: true,
        host: "server.example.test".into(),
        users: vec!["git".into()],
        hosts: vec![TrustedHostKey {
            key: ca.public_key().to_bytes().unwrap(),
            is_ca: true,
        }],
    }
}
async fn check(
    host: &ssh_key::PrivateKey,
    algorithm: &str,
    ca: &ssh_key::PrivateKey,
    principal: &str,
    expiry: u64,
    trusted: Policy,
) -> Result<()> {
    let mut certificate =
        ssh_key::certificate::Builder::new(vec![3; 32], host.public_key().clone(), 1, expiry)?;
    certificate.cert_type(ssh_key::certificate::CertType::Host)?;
    certificate.valid_principal(principal)?;
    let certificate = certificate.sign(ca)?;
    let certificate = russh::keys::Certificate::from_openssh(&certificate.to_openssh()?)?;
    let key = russh::keys::decode_secret_key(&host.to_openssh(Default::default())?, None)?;
    let config = Arc::new(server::Config {
        keys: vec![key],
        certificates: vec![certificate],
        preferred: russh::Preferred {
            key: Cow::Owned(vec![algorithm.parse()?]),
            ..Default::default()
        },
        ..Default::default()
    });
    let (client, stream) = tokio::io::duplex(65536);
    let count = Arc::new(AtomicUsize::new(0));
    let attempts = count.clone();
    let task = tokio::spawn(async move {
        if let Ok(session) = server::run_stream(config, stream, Server(count)).await {
            let _ = session.await;
        }
    });
    let result = firemage_identity_trust::probe_host_capability(client, trusted).await;
    task.abort();
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
    assert_eq!(result?, Some(false));
    Ok(())
}
#[tokio::test]
async fn ca_trust_verifies_signed_key_exchange_for_every_host_algorithm() -> Result<()> {
    let ca = ed25519();
    let expiry = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 3600;
    let rsa = openssl::rsa::Rsa::generate(2048)?;
    let pem = String::from_utf8(rsa.private_key_to_pem()?)?;
    let rsa = russh::keys::decode_secret_key(&pem, None)?;
    let rsa = ssh_key::PrivateKey::from_openssh(rsa.to_openssh(Default::default())?)?;
    for algorithm in [
        "ssh-ed25519",
        "ecdsa-sha2-nistp256",
        "ecdsa-sha2-nistp384",
        "ecdsa-sha2-nistp521",
        "rsa-sha2-512",
        "rsa-sha2-256",
        "ssh-rsa",
    ] {
        let host = if algorithm.starts_with("rsa-") || algorithm == "ssh-rsa" {
            rsa.clone()
        } else {
            ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, algorithm.parse()?)?
        };
        check(
            &host,
            algorithm,
            &ca,
            "server.example.test",
            expiry,
            policy(&ca),
        )
        .await?;
    }
    Ok(())
}
#[tokio::test]
async fn signed_exchange_does_not_bypass_ca_principal_or_expiry_policy() -> Result<()> {
    let ca = ed25519();
    let other = ed25519();
    let host = ed25519();
    let expiry = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 3600;
    for (signer, principal, before) in [
        (&other, "server.example.test", expiry),
        (&ca, "wrong.example.test", expiry),
        (&ca, "server.example.test", 2),
    ] {
        assert!(
            check(&host, "ssh-ed25519", signer, principal, before, policy(&ca))
                .await
                .is_err()
        );
    }
    Ok(())
}
