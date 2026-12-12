use super::RoutedClient;
use crate::{
    destination_targets,
    transport::{self, Stream},
};
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

impl RoutedClient {
    /// Keeps route and credential authority live for SSH and other managed TCP exchanges.
    pub async fn connect_stream(&self, host: &str, port: u16) -> anyhow::Result<Stream> {
        anyhow::ensure!(port > 0, "destination port must be nonzero");
        let mut socket = self
            .watch(async {
                self.ensure_authorized().await?;
                let targets = destination_targets(
                    host,
                    port,
                    self.dns,
                    &self.resolver,
                    &self.delegated_hosts,
                )
                .await?;
                let mut last = None;
                for target in targets {
                    match tokio::time::timeout(
                        std::time::Duration::from_secs(2),
                        transport::connect(
                            &target,
                            self.policy.proxy.as_ref(),
                            self.secrets.as_ref(),
                        ),
                    )
                    .await
                    {
                        Ok(Ok(stream)) => {
                            self.ensure_authorized().await?;
                            return Ok(stream);
                        }
                        Ok(Err(error)) if crate::is_unavailable(&error) => last = Some(error),
                        Ok(Err(error)) => return Err(error),
                        Err(_) => last = Some(anyhow::anyhow!("destination connection timed out")),
                    }
                }
                Err(last
                    .unwrap_or_else(|| anyhow::anyhow!("destination has no approved addresses")))
            })
            .await?;
        let (local, mut remote) = tokio::io::duplex(65536);
        let route = self.clone();
        let task = tokio::spawn(async move {
            let _ = route
                .watch_stream(async {
                    tokio::io::copy_bidirectional(&mut remote, &mut socket).await?;
                    Ok(())
                })
                .await;
        });
        Ok(Box::new(AuthorizedStream { local, task }))
    }

    // Established streams retain credential expiry and revocation, without the setup timeout.
    async fn watch_stream<T>(
        &self,
        work: impl std::future::Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        let expiry = async {
            match self.credential_deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending::<()>().await,
            }
        };
        let monitor = async {
            let period = std::time::Duration::from_millis(500);
            let mut interval =
                tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            loop {
                interval.tick().await;
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    self.authorizer.ensure_authorized(),
                )
                .await;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => return error,
                    Err(_) => return anyhow::anyhow!("stream authorization timed out"),
                }
            }
        };
        tokio::select! {
            result = work => result,
            _ = expiry => anyhow::bail!("stream credentials expired"),
            error = monitor => Err(error),
        }
    }
}

struct AuthorizedStream {
    local: tokio::io::DuplexStream,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for AuthorizedStream {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl AsyncRead for AuthorizedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.local).poll_read(cx, buffer)
    }
}
impl AsyncWrite for AuthorizedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.local).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.local).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.local).poll_shutdown(cx)
    }
}
