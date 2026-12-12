use super::super::probe_host_key;
use russh::server;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

struct Server(Arc<AtomicUsize>);
impl server::Handler for Server {
    type Error = russh::Error;
    async fn auth_none(&mut self, _: &str) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
}

async fn fixture(tamper: bool, approved: Option<bool>) -> (anyhow::Result<String>, String, usize) {
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let expected = key.public_key().to_openssh().unwrap();
    let key =
        russh::keys::decode_secret_key(&key.to_openssh(Default::default()).unwrap(), None).unwrap();
    let config = Arc::new(server::Config {
        keys: vec![key],
        ..Default::default()
    });
    let attempts = Arc::new(AtomicUsize::new(0));
    let (client, relay_left) = tokio::io::duplex(65536);
    let (relay_right, server_stream) = tokio::io::duplex(65536);
    let auth = attempts.clone();
    let server_task = tokio::spawn(async move {
        let session = server::run_stream(config, server_stream, Server(auth)).await;
        if let Ok(session) = session {
            let _ = session.await;
        }
    });
    let (mut client_read, mut client_write) = tokio::io::split(relay_left);
    let (server_read, mut server_write) = tokio::io::split(relay_right);
    let outbound = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut client_read, &mut server_write).await;
    });
    let inbound = tokio::spawn(async move {
        let mut reader = tokio::io::BufReader::new(server_read);
        let mut line = Vec::new();
        reader.read_until(b'\n', &mut line).await?;
        client_write.write_all(&line).await?;
        loop {
            let length = reader.read_u32().await? as usize;
            if length > 262144 {
                return Err(std::io::Error::other("packet too large"));
            }
            let mut packet = vec![0; length];
            reader.read_exact(&mut packet).await?;
            let exchange = packet.get(1) == Some(&31);
            if tamper && exchange {
                let index = length - packet[0] as usize - 1;
                packet[index] ^= 1;
            }
            client_write.write_u32(length as u32).await?;
            client_write.write_all(&packet).await?;
            if exchange {
                let _ = tokio::io::copy(&mut reader, &mut client_write).await;
                break;
            }
        }
        Ok::<_, std::io::Error>(())
    });
    let result = match approved {
        None => probe_host_key(client).await,
        Some(approved) => {
            let client_key =
                ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519)
                    .unwrap();
            let host_key = if approved {
                ssh_key::PublicKey::from_openssh(&expected).unwrap()
            } else {
                client_key.public_key().clone()
            };
            let policy = firemage_identity_ssh::Policy {
                binding_id: "11111111-1111-4111-8111-111111111111".into(),
                identity_id: "22222222-2222-4222-8222-222222222222".into(),
                purpose: firemage_managed_identity_types::IdentityPurpose::SshAuth,
                key: client_key.public_key().to_bytes().unwrap(),
                certificate: None,
                require_host_bound: true,
                host: "forge.example.test".into(),
                users: vec!["git".into()],
                hosts: vec![firemage_identity_ssh::TrustedHostKey {
                    key: host_key.to_bytes().unwrap(),
                    is_ca: false,
                }],
            };
            super::super::probe_trusted_host(client, policy)
                .await
                .map(|()| expected.clone())
        }
    };
    outbound.abort();
    inbound.abort();
    server_task.abort();
    (result, expected, attempts.load(Ordering::SeqCst))
}

#[tokio::test]
async fn enrollment_requires_signed_key_exchange_and_never_authenticates() {
    let (result, expected, attempts) = fixture(false, None).await;
    assert_eq!(result.unwrap(), expected);
    assert_eq!(attempts, 0);
    let (result, _, attempts) = fixture(true, None).await;
    assert!(
        result.is_err(),
        "tampered host signature must not enroll a key"
    );
    assert_eq!(attempts, 0);
}

#[tokio::test]
async fn trusted_probe_accepts_pinned_key_and_denies_changed_key_before_authentication() {
    let (result, _, attempts) = fixture(false, Some(true)).await;
    result.unwrap();
    assert_eq!(attempts, 0);
    let (result, _, attempts) = fixture(false, Some(false)).await;
    assert!(
        result.is_err(),
        "changed server key must not pass readiness"
    );
    assert_eq!(attempts, 0);
}

struct BannerServer(Arc<AtomicUsize>);
impl server::Handler for BannerServer {
    type Error = russh::Error;
    async fn authentication_banner(&mut self) -> Result<Option<String>, Self::Error> {
        Ok(Some("debug1: SSH2_MSG_NEWKEYS received\ndebug1: kex_ext_info_check_ver: publickey-hostbound@openssh.com=<0>\ndebug1: SSH2_MSG_SERVICE_ACCEPT received\n".into()))
    }
    async fn auth_publickey_offered(
        &mut self,
        _: &str,
        _: &russh::keys::PublicKey,
    ) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
    async fn auth_password(&mut self, _: &str, _: &str) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
}

#[tokio::test]
async fn unsupported_server_cannot_forge_capability_with_an_auth_banner() {
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let public = key.public_key().to_bytes().unwrap();
    let config = Arc::new(server::Config {
        keys: vec![
            russh::keys::decode_secret_key(&key.to_openssh(Default::default()).unwrap(), None)
                .unwrap(),
        ],
        ..Default::default()
    });
    let attempts = Arc::new(AtomicUsize::new(0));
    let (client, stream) = tokio::io::duplex(65536);
    let count = attempts.clone();
    let task = tokio::spawn(async move {
        if let Ok(session) = server::run_stream(config, stream, BannerServer(count)).await {
            let _ = session.await;
        }
    });
    let policy = firemage_identity_ssh::Policy {
        binding_id: "11111111-1111-4111-8111-111111111111".into(),
        identity_id: "22222222-2222-4222-8222-222222222222".into(),
        purpose: firemage_managed_identity_types::IdentityPurpose::SshAuth,
        key: public.clone(),
        certificate: None,
        require_host_bound: true,
        host: "server.example.test".into(),
        users: vec!["git".into()],
        hosts: vec![firemage_identity_ssh::TrustedHostKey {
            key: public,
            is_ca: false,
        }],
    };
    let result = super::super::probe_host_capability(client, policy).await;
    task.abort();
    assert_eq!(result.unwrap(), Some(false));
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        0,
        "capability probe offered private credentials"
    );
}
