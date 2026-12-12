use super::until_update;
use axum::body::{Body, Bytes, to_bytes};
use futures_util::{StreamExt, stream};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

// A body cut by an update fails the transfer, so a client never mistakes it for a whole
// file; a body the update does not interrupt passes through unchanged.
#[tokio::test]
async fn an_update_fails_a_streaming_body_instead_of_ending_it() {
    let token = CancellationToken::new();
    let whole = until_update(Body::from("done"), token.clone());
    assert_eq!(to_bytes(whole, 16).await.unwrap().as_ref(), b"done");
    let rows = stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"row\n")) })
        .chain(stream::pending());
    let cut = until_update(Body::from_stream(rows), token.clone());
    token.cancel();
    let read = tokio::time::timeout(Duration::from_secs(5), to_bytes(cut, 1024))
        .await
        .expect("a cancelled body must end");
    assert!(read.is_err());
}
