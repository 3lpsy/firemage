use super::body::{UPLOAD_IDLE, Upload};
use crate::{http::Body, timeout::UpstreamTimeout};
use anyhow::Result;
use hyper::{Request, Response, body::Incoming, client::conn::http1::SendRequest};
use std::{sync::atomic::Ordering, time::Duration};

/// Waits for response headers. With a streamed upload, `budget` starts once the guest has
/// sent the whole body, and a body that stalls for `UPLOAD_IDLE` fails the request.
pub(super) async fn send(
    sender: &mut SendRequest<Body>,
    request: Request<Body>,
    upload: Option<Upload>,
    budget: Duration,
) -> Result<Response<Incoming>> {
    let response = sender.send_request(request);
    tokio::pin!(response);
    if let Some(Upload {
        bytes,
        expected,
        mut finished,
    }) = upload
    {
        let mut seen = 0;
        while expected.is_none_or(|length| seen < length) {
            tokio::select! {
                result = &mut response => return Ok(result?),
                _ = &mut finished => break,
                _ = tokio::time::sleep(UPLOAD_IDLE) => {
                    let now = bytes.load(Ordering::Relaxed);
                    let is_complete = expected.is_some_and(|length| now >= length);
                    anyhow::ensure!(now != seen || is_complete, "request body stalled");
                    seen = now;
                }
            }
        }
    }
    Ok(tokio::time::timeout(budget, response)
        .await
        .map_err(|_| UpstreamTimeout(budget))??)
}
