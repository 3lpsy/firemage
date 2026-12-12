use crate::{failure::Failure, transport::Operation};
use russh::{
    client,
    keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate},
};
use std::{
    io::{self, Read, Write},
    sync::Arc,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Handler {
    key: String,
}
impl client::Handler for Handler {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(key
            .public_key()
            .to_openssh()
            .is_ok_and(|key| key == self.key))
    }
}
pub(crate) struct Stream {
    operation: Arc<Operation>,
    stream: russh::ChannelStream<client::Msg>,
    _session: client::Handle<Handler>,
    negotiating: bool,
    buffered: std::io::Cursor<Vec<u8>>,
}
pub(crate) fn connect(operation: Arc<Operation>, source: &str) -> anyhow::Result<Stream> {
    let captured = operation.clone();
    operation.handle.block_on(async move {
        let url = url::Url::parse(source)?;
        let host = url
            .host_str()
            .ok_or_else(|| firemage_errors::invalid!("SSH host missing"))?;
        let port = url.port().unwrap_or(22);
        let auth = captured
            .context
            .auth
            .ssh
            .as_ref()
            .ok_or_else(|| firemage_errors::invalid!("SSH credentials missing"))?;
        let probe = captured.context.client.connect_stream(host, port).await?;
        let key = firemage_identity_trust::probe_host_key(probe).await?;
        captured
            .context
            .trust
            .ensure_host_key(host, port, &key)
            .await
            .map_err(|_| captured.fail(Failure::HostKey))?;
        let stream = captured.context.client.connect_stream(host, port).await?;
        let config = Arc::new(client::Config {
            inactivity_timeout: Some(std::time::Duration::from_secs(60)),
            ..Default::default()
        });
        let mut session = client::connect_stream(config, stream, Handler { key }).await?;
        let passphrase = auth
            .passphrase_secret
            .as_deref()
            .map(|name| captured.context.secrets.value(name))
            .transpose()?;
        let private = russh::keys::decode_secret_key(
            captured.context.secrets.value(&auth.private_key_secret)?,
            passphrase,
        )
        .map_err(|_| captured.fail(Failure::PrivateKey))?;
        let hash = session.best_supported_rsa_hash().await?.flatten();
        if !session
            .authenticate_publickey(
                &auth.username,
                PrivateKeyWithHashAlg::new(Arc::new(private), hash),
            )
            .await?
            .success()
        {
            return Err(captured.fail(Failure::Authentication));
        }
        let channel = session.channel_open_session().await?;
        let path = repository_path(&url)?;
        channel
            .exec(true, format!("git-upload-pack '{path}'"))
            .await?;
        Ok(Stream {
            operation: captured,
            stream: channel.into_stream(),
            _session: session,
            negotiating: false,
            buffered: std::io::Cursor::new(Vec::new()),
        })
    })
}
fn repository_path(url: &url::Url) -> anyhow::Result<String> {
    let mut bytes = Vec::new();
    let mut encoded = url.path().as_bytes().iter().copied();
    while let Some(byte) = encoded.next() {
        if byte == b'%' {
            let digits = [encoded.next(), encoded.next()];
            let digits = digits.map(|digit| digit.and_then(|digit| char::from(digit).to_digit(16)));
            let [Some(high), Some(low)] = digits else {
                return Err(firemage_errors::invalid!("invalid SSH repository escape"));
            };
            bytes.push((high * 16 + low) as u8);
        } else {
            bytes.push(byte);
        }
    }
    let path = String::from_utf8(bytes)?;
    firemage_errors::ensure_valid!(
        path.starts_with('/') && !path.contains('\'') && !path.chars().any(char::is_control),
        "invalid SSH repository path"
    );
    Ok(path.strip_prefix("/~/").unwrap_or(&path).to_owned())
}
impl Read for Stream {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.operation.ensure_active().map_err(io::Error::other)?;
        if self.buffered.position() < self.buffered.get_ref().len() as u64 {
            return std::io::Read::read(&mut self.buffered, bytes);
        }
        if !self.negotiating {
            let count = self.operation.handle.block_on(self.stream.read(bytes))?;
            self.operation.charge(count).map_err(io::Error::other)?;
            return Ok(count);
        }
        let response = self.operation.handle.block_on(async {
            let mut response = Vec::new();
            let mut sideband = false;
            loop {
                let mut prefix = [0u8; 4];
                self.stream.read_exact(&mut prefix).await?;
                let length = usize::from_str_radix(
                    std::str::from_utf8(&prefix).map_err(io::Error::other)?,
                    16,
                )
                .map_err(io::Error::other)?;
                response.extend_from_slice(&prefix);
                if length == 0 {
                    break;
                }
                if !(4..=65520).contains(&length) {
                    return Err(io::Error::other("invalid Git SSH packet"));
                }
                let start = response.len();
                response.resize(start + length - 4, 0);
                self.stream.read_exact(&mut response[start..]).await?;
                if response.len() as u64 > self.operation.context.maximum_bytes {
                    return Err(io::Error::other("Git SSH response exceeds asset limit"));
                }
                let payload = &response[start..];
                sideband |= payload.first().is_some_and(|byte| matches!(byte, 1..=3));
                if !sideband && !(payload.starts_with(b"NAK") || payload.starts_with(b"ACK")) {
                    return Err(io::Error::other("unsupported Git SSH response"));
                }
                if !sideband && payload.starts_with(b"ACK") && !payload.ends_with(b"ready\n") {
                    break;
                }
            }
            Ok::<_, io::Error>(response)
        })?;
        self.operation
            .charge(response.len())
            .map_err(io::Error::other)?;
        crate::pack::validate_response(&response, &self.operation).map_err(|error| {
            self.operation.record(crate::failure::Cause::pack(&error));
            io::Error::other(error)
        })?;
        self.buffered = std::io::Cursor::new(response);
        std::io::Read::read(&mut self.buffered, bytes)
    }
}
impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.operation.ensure_active().map_err(io::Error::other)?;
        self.negotiating = true;
        self.operation.handle.block_on(self.stream.write(bytes))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.operation.handle.block_on(self.stream.flush())
    }
}
