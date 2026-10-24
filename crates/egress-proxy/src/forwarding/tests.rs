use super::body::{SIGNED_BODY_LIMIT, buffer};
use bytes::Bytes;
use http_body_util::Full;
use std::sync::Arc;
use tokio::sync::Semaphore;

#[tokio::test]
async fn buffered_bodies_share_one_byte_budget() {
    let budget = Arc::new(Semaphore::new(10));
    let body = || Full::new(Bytes::from_static(b"12345678"));
    let (first, held) = buffer(body(), &budget).await.unwrap();
    assert_eq!(first, "12345678");
    assert!(buffer(body(), &budget).await.is_err());
    drop(held);
    assert!(buffer(body(), &budget).await.is_ok());
}

#[tokio::test]
async fn signed_bodies_stop_at_the_limit() {
    let budget = Arc::new(Semaphore::new(super::BUFFERED_BODY_BUDGET));
    let body = Full::new(Bytes::from(vec![0; SIGNED_BODY_LIMIT + 1]));
    assert!(buffer(body, &budget).await.is_err());
    assert_eq!(budget.available_permits(), super::BUFFERED_BODY_BUDGET);
}
