use super::tls_events::{Failure, retain};
use super::{
    loading::tls_target_id,
    state::{Credentials, Worker},
};
use firemage_egress_proxy::{ClientIdentityConnector, ClientIdentityRequest};
use firemage_outbound::transport::Stream;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
pub(crate) struct Connector {
    pub db: firemage_queries::DatabaseConnection,
    pub authority: firemage_runtime_hardware::OwnerAuthority,
    pub state: Credentials,
}
impl ClientIdentityConnector for Connector {
    fn connect(
        &self,
        request: ClientIdentityRequest,
        stream: Stream,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Stream>> + Send>> {
        let (db, state) = (self.db.clone(), self.state.clone());
        let authority = self.authority.clone();
        Box::pin(async move {
            let started = std::time::Instant::now();
            let mut context = None;
            let result = connect(&db, &authority, &state, &request, stream, &mut context).await;
            retain(
                &db,
                &request,
                context,
                result.as_ref().err(),
                started.elapsed(),
            )
            .await;
            result
        })
    }
}
async fn connect(
    db: &firemage_queries::DatabaseConnection,
    authority: &firemage_runtime_hardware::OwnerAuthority,
    state: &Credentials,
    request: &ClientIdentityRequest,
    mut stream: Stream,
    context: &mut Option<(String, Option<String>, firemage_wire::ManagedIdentity)>,
) -> anyhow::Result<Stream> {
    let (owner, start, generation, revision, trusts, worker) = {
        let active = state.active.lock().await;
        let active = active
            .get(&(
                request.vm.clone(),
                request.credential.identity_id.clone(),
                true,
            ))
            .ok_or_else(|| anyhow::anyhow!(Failure::Unavailable))?;
        *context = Some((
            active.owner.clone(),
            active.run.clone(),
            active.metadata.clone(),
        ));
        state
            .ensure_active_unlock(active)
            .await
            .map_err(|failure| {
                if failure == super::admission::UnlockFailure::Expired {
                    Failure::Expired
                } else {
                    Failure::Revoked
                }
            })?;
        anyhow::ensure!(
            active
                .metadata
                .active
                .certificate
                .as_ref()
                .is_some_and(|cert| cert.valid_after <= firemage_queries::now()
                    && cert.valid_before > firemage_queries::now()),
            Failure::Expired
        );
        let Worker::Tls(worker) = &active.worker else {
            anyhow::bail!("credential is not an HTTPS client identity");
        };
        (
            active.owner.clone(),
            active.process_start.clone(),
            active.generation,
            active.binding_revision,
            active.trust_generations.clone(),
            worker.clone(),
        )
    };
    authority
        .ensure(&owner)
        .await
        .map_err(|_| Failure::OwnerDisabled)?;
    let vm = firemage_queries::vm(db, &owner, &request.vm).await?;
    anyhow::ensure!(
        vm.state == "running"
            && vm.process_start.as_deref() == Some(&start)
            && vm
                .pid
                .is_some_and(|pid| firemage_runtime_process::is_alive(pid, &start)),
        Failure::Revoked
    );
    let identity =
        firemage_queries::managed_identity(db, &owner, &request.credential.identity_id).await?;
    anyhow::ensure!(
        identity.enabled && identity.generation as u64 == generation,
        Failure::Revoked
    );
    let (current_revision, _) =
        firemage_queries::identity_bindings(db, &owner, &request.vm).await?;
    anyhow::ensure!(current_revision == revision, Failure::Revoked);
    for (id, generation) in trusts {
        let trust = firemage_queries::server_trust(db, &owner, &id).await?;
        anyhow::ensure!(trust.generation as u64 == generation, Failure::TrustChanged);
    }
    let target = tls_target_id(
        &request.host,
        request.port,
        request.credential.server_trust_id.as_deref(),
    );
    let (bridge, worker_stream) = std::os::unix::net::UnixStream::pair()?;
    bridge.set_nonblocking(true)?;
    let mut bridge = tokio::net::UnixStream::from_std(bridge)?;
    let cancel = request.cancel.child_token();
    let bridge_cancel = cancel.clone();
    let transfer = tokio::spawn(async move {
        tokio::select! {_=bridge_cancel.cancelled()=>{},_=tokio::io::copy_bidirectional(&mut stream,&mut bridge)=>{}}
    });
    let guard = Bridge {
        cancel,
        task: transfer.abort_handle(),
    };
    let connected = tokio::select! {result=worker.connect(&target,worker_stream)=>result,_=request.cancel.cancelled()=>Err(anyhow::anyhow!(Failure::Canceled))};
    let plain = connected?;
    Ok(Box::new(Plain {
        stream: plain,
        _bridge: guard,
    }) as Stream)
}

struct Bridge {
    cancel: tokio_util::sync::CancellationToken,
    task: tokio::task::AbortHandle,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.task.abort();
    }
}
struct Plain {
    stream: tokio::net::UnixStream,
    _bridge: Bridge,
}
impl AsyncRead for Plain {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl AsyncWrite for Plain {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
