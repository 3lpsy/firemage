use anyhow::Result;
use firemage_ssh_probe::{Options, probe};
use russh::server;
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

struct Server;
impl server::Handler for Server {
    type Error = russh::Error;
}

async fn fixture(prefix: Option<u8>) -> Result<Option<bool>> {
    let key = ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519)?;
    let public = key.public_key().to_bytes()?;
    let config = Arc::new(server::Config {
        keys: vec![russh::keys::decode_secret_key(
            &key.to_openssh(Default::default())?,
            None,
        )?],
        ..Default::default()
    });
    let (client, left) = tokio::io::duplex(65536);
    let (right, stream) = tokio::io::duplex(65536);
    let server = tokio::spawn(async move {
        if let Ok(session) = server::run_stream(config, stream, Server).await {
            let _ = session.await;
        }
    });
    let (mut from_client, mut to_client) = tokio::io::split(left);
    let (from_server, mut to_server) = tokio::io::split(right);
    let outbound = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut from_client, &mut to_server).await;
    });
    let inbound = tokio::spawn(async move {
        let mut from_server = tokio::io::BufReader::new(from_server);
        let mut line = Vec::new();
        from_server.read_until(b'\n', &mut line).await?;
        to_client.write_all(&line).await?;
        loop {
            let length = from_server.read_u32().await? as usize;
            anyhow::ensure!(length <= 262144, "fixture packet too large");
            let mut packet = vec![0; length];
            from_server.read_exact(&mut packet).await?;
            to_client.write_u32(length as u32).await?;
            to_client.write_all(&packet).await?;
            if packet.get(1) == Some(&21) {
                break;
            }
        }
        if let Some(byte) = prefix {
            to_client.write_all(&[byte]).await?;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        Ok::<_, anyhow::Error>(())
    });
    let result = probe(
        client,
        Options {
            extensions: true,
            ..Default::default()
        },
        |key| {
            anyhow::ensure!(key == public, "changed key");
            Ok(())
        },
    )
    .await;
    server.abort();
    outbound.abort();
    inbound.abort();
    Ok(result?.host_bound)
}

#[tokio::test]
async fn idle_capability_timeout_is_distinct_from_an_incomplete_encrypted_packet() -> Result<()> {
    assert_eq!(fixture(None).await?, None);
    let error = fixture(Some(0)).await.unwrap_err();
    assert!(error.to_string().contains("incomplete"), "{error:#}");
    Ok(())
}
