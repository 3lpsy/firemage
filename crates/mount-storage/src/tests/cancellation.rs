use super::*;
use firemage_mount_sync::Endpoint;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Authorization(Arc<AtomicBool>);
#[async_trait::async_trait]
impl RequestAuthorizer for Authorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_revoked(), "revoked");
        Ok(())
    }
    fn is_revoked(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[tokio::test]
async fn endpoint_revocation_cancels_a_stalled_http_response_body() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (admitted, started) = tokio::sync::oneshot::channel();
    let origin = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut headers = Vec::new();
        loop {
            let byte = socket.read_u8().await.unwrap();
            headers.push(byte);
            if headers.ends_with(b"\r\n\r\n") {
                break;
            }
            assert!(headers.len() < 16384);
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 999999\r\n\r\n<ListBucketResult>")
            .await
            .unwrap();
        admitted.send(()).unwrap();
        let mut probe = [0; 1];
        socket.read(&mut probe).await.unwrap()
    });
    let revoked = Arc::new(AtomicBool::new(false));
    let storage = storage_at(endpoint)
        .await
        .with_authorizer(Arc::new(Authorization(revoked.clone())));
    let operation = tokio::task::spawn_blocking(move || {
        let mut endpoint = S3Endpoint::new(storage).unwrap();
        endpoint.scan()
    });
    tokio::time::timeout(Duration::from_secs(2), started)
        .await
        .unwrap()
        .unwrap();
    revoked.store(true, Ordering::Release);
    let error = tokio::time::timeout(Duration::from_secs(2), operation)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.to_string(), "mount storage lease revoked");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), origin)
            .await
            .unwrap()
            .unwrap(),
        0,
        "revocation retained the pending HTTP transport"
    );
}

#[tokio::test]
async fn cached_revocation_prevents_polling_and_cancels_a_pending_lease() {
    let polled = AtomicBool::new(false);
    let result = crate::cancellation::run_cancellable(
        async {
            polled.store(true, Ordering::Release);
            Ok(())
        },
        || true,
    )
    .await;
    assert!(result.is_err() && !polled.load(Ordering::Acquire));
    let lease = StorageLease::new(1).unwrap();
    let current = lease.clone();
    let revoker = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        lease.revoke();
    });
    let operation =
        crate::cancellation::run_cancellable(std::future::pending::<anyhow::Result<()>>(), || {
            current.ensure_current(1).is_err()
        });
    assert!(
        tokio::time::timeout(Duration::from_secs(1), operation)
            .await
            .unwrap()
            .is_err()
    );
    revoker.await.unwrap();
}
