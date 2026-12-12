use anyhow::Result;
use firemage_ssh_probe::{Options, probe};
use russh::{Preferred, server};
use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

struct Server(Arc<AtomicUsize>);
impl server::Handler for Server {
    type Error = russh::Error;
    async fn auth_none(&mut self, _: &str) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
    async fn auth_password(&mut self, _: &str, _: &str) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
    async fn auth_publickey_offered(
        &mut self,
        _: &str,
        _: &russh::keys::PublicKey,
    ) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(server::Auth::reject())
    }
}
async fn check(preferred: Preferred, host: &ssh_key::PrivateKey) -> Result<()> {
    let expected = host.public_key().to_bytes()?;
    let key = russh::keys::decode_secret_key(&host.to_openssh(Default::default())?, None)?;
    let config = Arc::new(server::Config {
        keys: vec![key],
        preferred,
        ..Default::default()
    });
    let (client, stream) = tokio::io::duplex(512 * 1024);
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let task = tokio::spawn(async move {
        if let Ok(session) = server::run_stream(config, stream, Server(count)).await {
            let _ = session.await;
        }
    });
    let result = probe(
        client,
        Options {
            extensions: true,
            ..Default::default()
        },
        |blob| {
            anyhow::ensure!(blob == expected, "changed host key");
            Ok(())
        },
    )
    .await;
    task.abort();
    let result = result?;
    assert_eq!(result.public_key, *host.public_key());
    assert_eq!(result.host_bound, Some(false));
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
    Ok(())
}
// The in-memory peers exercise every DH group regardless of the CPU time available.
#[tokio::test(start_paused = true)]
async fn every_default_kex_interoperates_without_authentication() -> Result<()> {
    let host = ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519)?;
    for algorithm in [
        "mlkem768x25519-sha256",
        "curve25519-sha256",
        "curve25519-sha256@libssh.org",
        "diffie-hellman-group-exchange-sha256",
        "diffie-hellman-group18-sha512",
        "diffie-hellman-group17-sha512",
        "diffie-hellman-group16-sha512",
        "diffie-hellman-group15-sha512",
        "diffie-hellman-group14-sha256",
    ] {
        eprintln!("KEX {algorithm}");
        let kex = vec![
            algorithm.try_into().unwrap(),
            russh::kex::EXTENSION_SUPPORT_AS_SERVER,
            russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
        ];
        check(
            Preferred {
                kex: Cow::Owned(kex),
                ..Default::default()
            },
            &host,
        )
        .await?;
    }
    Ok(())
}
#[tokio::test]
async fn every_default_cipher_and_mac_interoperates() -> Result<()> {
    let host = ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519)?;
    for cipher in [
        "chacha20-poly1305@openssh.com",
        "aes256-gcm@openssh.com",
        "aes256-ctr",
        "aes192-ctr",
        "aes128-ctr",
    ] {
        eprintln!("cipher {cipher}");
        check(
            Preferred {
                cipher: Cow::Owned(vec![cipher.try_into().unwrap()]),
                ..Default::default()
            },
            &host,
        )
        .await?;
    }
    for mac in [
        "hmac-sha2-512-etm@openssh.com",
        "hmac-sha2-256-etm@openssh.com",
        "hmac-sha2-512",
        "hmac-sha2-256",
    ] {
        eprintln!("MAC {mac}");
        check(
            Preferred {
                cipher: Cow::Owned(vec!["aes128-ctr".try_into().unwrap()]),
                mac: Cow::Owned(vec![mac.try_into().unwrap()]),
                ..Default::default()
            },
            &host,
        )
        .await?;
    }
    Ok(())
}
#[tokio::test]
async fn every_default_host_signature_interoperates() -> Result<()> {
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
        eprintln!("host {algorithm}");
        let name = if algorithm.starts_with("rsa-") {
            "ssh-rsa"
        } else {
            algorithm
        };
        let host = if name == "ssh-rsa" {
            rsa.clone()
        } else {
            ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, name.parse()?)?
        };
        check(
            Preferred {
                key: Cow::Owned(vec![algorithm.parse()?]),
                ..Default::default()
            },
            &host,
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn non_strict_exchange_preserves_packet_sequence() -> Result<()> {
    let host = ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519)?;
    check(
        Preferred {
            kex: Cow::Owned(vec![
                russh::kex::CURVE25519,
                russh::kex::EXTENSION_SUPPORT_AS_SERVER,
            ]),
            ..Default::default()
        },
        &host,
    )
    .await
}
