use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

pub struct MountChannel {
    socket: WebSocketStream<reqwest::Upgraded>,
    pub epoch: u64,
}
impl super::Client {
    /// `identity` names the local directory; `rebind` accepts one the mount has not synced before.
    pub async fn mount_channel(
        &self,
        id: &str,
        identity: &str,
        rebind: bool,
        revision: u64,
    ) -> anyhow::Result<MountChannel> {
        anyhow::ensure!(uuid::Uuid::parse_str(id).is_ok(), "invalid mount ID");
        anyhow::ensure!(
            firemage_wire::is_tree_identity(identity),
            "invalid mount source identity"
        );
        anyhow::ensure!(revision > 0, "invalid mount revision");
        let path = format!(
            "/v1/mounts/{id}/source?identity={identity}&rebind={rebind}&revision={revision}"
        );
        let (socket, headers) = self.websocket(&path, &["firemage-mount"]).await?;
        let epoch = headers
            .get("x-firemage-mount-epoch")
            .ok_or_else(|| anyhow::anyhow!("missing mount epoch"))?
            .to_str()?
            .parse::<u64>()?;
        anyhow::ensure!(epoch > 0, "invalid mount epoch");
        Ok(MountChannel { socket, epoch })
    }
}
impl MountChannel {
    /// Carries opaque protocol bytes; filesystem requests are parsed only in the local worker.
    pub async fn relay(mut self, stream: std::os::unix::net::UnixStream) -> anyhow::Result<()> {
        stream.set_nonblocking(true)?;
        let mut stream = tokio::net::UnixStream::from_std(stream)?;
        let mut bytes = vec![0; 65536];
        let mut ping = tokio::time::interval(Duration::from_secs(20));
        loop {
            tokio::select! {
                message = self.socket.next() => match message {
                    Some(Ok(Message::Binary(bytes))) => tokio::time::timeout(Duration::from_secs(10), stream.write_all(&bytes)).await??,
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => { self.socket.flush().await?; },
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(error)) => return Err(error.into()),
                    _ => anyhow::bail!("invalid mount channel frame"),
                },
                count = stream.read(&mut bytes) => {
                    let count = count?; if count == 0 { break; }
                    tokio::time::timeout(Duration::from_secs(10), self.socket.send(Message::Binary(bytes[..count].to_vec().into()))).await??;
                }
                _ = ping.tick() => {
                    tokio::time::timeout(Duration::from_secs(5), self.socket.send(Message::Ping(Vec::new().into()))).await??;
                }
            }
        }
        Ok(())
    }
}
