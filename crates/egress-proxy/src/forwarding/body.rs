use crate::{
    counting::CountedBody,
    http::{Body, BoxError},
};
use anyhow::{Result, anyhow};
use bytes::{Bytes, BytesMut};
use http_body_util::{BodyExt, Full};
use hyper::body::{Body as _, Incoming};
use std::sync::{Arc, atomic::AtomicU64};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

/// Largest body the proxy buffers for signing.
pub(crate) const SIGNED_BODY_LIMIT: usize = 16 * 1024 * 1024;
/// Bytes all signed bodies of one manager may hold at once.
pub(crate) const BUFFERED_BODY_BUDGET: usize = 256 * 1024 * 1024;
/// Time the guest has to send a body that must be buffered for signing.
const BUFFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// A streamed upload fails when no bytes arrive for this long.
pub(crate) const UPLOAD_IDLE: std::time::Duration = std::time::Duration::from_secs(60);

/// A guest body ready to forward: buffered when it must be signed, streamed otherwise.
pub(crate) struct Outgoing {
    pub body: Body,
    pub signed: Option<Bytes>,
    pub upload: Option<Upload>,
    /// Budget held by a buffered body until the request has been sent.
    pub held: Option<OwnedSemaphorePermit>,
}

impl Outgoing {
    pub async fn prepare(body: Incoming, sign: bool, budget: &Arc<Semaphore>) -> Result<Self> {
        if !sign {
            let (body, upload) = stream(body.map_err(Into::into).boxed());
            return Ok(Self {
                body,
                signed: None,
                upload: Some(upload),
                held: None,
            });
        }
        let (bytes, held) = tokio::time::timeout(BUFFER_TIMEOUT, buffer(body, budget)).await??;
        Ok(Self {
            body: Full::new(bytes.clone())
                .map_err(|never| match never {})
                .boxed(),
            signed: Some(bytes),
            upload: None,
            held: Some(held),
        })
    }
}

/// Collects a body to sign, holding its bytes against the shared `budget` until the permit drops.
pub(crate) async fn buffer<B>(
    body: B,
    budget: &Arc<Semaphore>,
) -> Result<(Bytes, OwnedSemaphorePermit)>
where
    B: hyper::body::Body<Data = Bytes> + Unpin,
    B::Error: Into<BoxError>,
{
    let mut body = body;
    let mut data = BytesMut::new();
    let mut held = budget
        .clone()
        .try_acquire_many_owned(0)
        .map_err(|_| anyhow!("request body budget closed"))?;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| anyhow!("request body is invalid"))?;
        let Some(chunk) = frame.data_ref() else {
            continue;
        };
        anyhow::ensure!(
            data.len() + chunk.len() <= SIGNED_BODY_LIMIT,
            "signed request body exceeds 16 MiB"
        );
        let permit = budget
            .clone()
            .try_acquire_many_owned(chunk.len() as u32)
            .map_err(|_| anyhow!("proxy is buffering too many request bodies"))?;
        held.merge(permit);
        data.extend_from_slice(chunk);
    }
    Ok((data.freeze(), held))
}

/// Progress of a streamed upload: bytes so far and a signal when the body ends or is dropped.
pub(crate) struct Upload {
    pub bytes: Arc<AtomicU64>,
    /// Declared length; the upload is complete once this many bytes went out.
    pub expected: Option<u64>,
    pub finished: oneshot::Receiver<()>,
}

/// Wraps a guest body for streaming to the upstream without buffering it.
pub(crate) fn stream(body: Body) -> (Body, Upload) {
    let expected = body.size_hint().exact();
    let (done, finished) = oneshot::channel();
    let counted = CountedBody::new(body, move |_| {
        let _ = done.send(());
    });
    let bytes = counted.progress();
    let body = counted.boxed();
    (
        body,
        Upload {
            bytes,
            expected,
            finished,
        },
    )
}
