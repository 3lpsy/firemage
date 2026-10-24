#[path = "client_identity/composed_tls.rs"]
mod composed_tls;
#[path = "client_identity/fixture.rs"]
mod fixture;
#[path = "client_identity/tls_fixture.rs"]
mod tls_fixture;
use fixture::{FIRST, Fixture, SECOND};
use std::time::Duration;

#[tokio::test]
async fn rewritten_origins_and_vm_credentials_reach_the_connector_without_http_leakage() {
    let mut f = Fixture::new().await;
    f.register("first-vm", 2, FIRST).await;
    f.register("second-vm", 3, SECOND).await;
    for (guest, vm, identity) in [(2, "first-vm", FIRST), (3, "second-vm", SECOND)] {
        let response = f.get(guest);
        let attempt = f.attempt().await;
        assert_eq!(attempt.request.vm, vm);
        assert_eq!(attempt.request.credential.identity_id, identity);
        assert_eq!(attempt.request.host, "127.0.0.1");
        assert_eq!(attempt.request.port, f.origin);
        assert!(
            f.requests.try_recv().is_err(),
            "HTTP was sent before client identity handshake"
        );
        attempt.complete.send(true).unwrap();
        assert_eq!(response.await.unwrap().unwrap().status(), 200);
        let request = String::from_utf8(f.request().await).unwrap().to_lowercase();
        assert!(request.contains(&format!("host: 127.0.0.1:{}", f.origin)));
    }
    f.manager.shutdown().await;
}

#[tokio::test]
async fn rejected_identity_has_no_anonymous_fallback_and_http_cannot_use_it() {
    let mut f = Fixture::new().await;
    f.register("vm", 2, FIRST).await;
    let response = f.get(2);
    f.attempt().await.complete.send(false).unwrap();
    assert_eq!(response.await.unwrap().unwrap().status(), 403);
    assert!(
        f.request().await.is_empty(),
        "rejected identity leaked request bytes"
    );
    let response = f
        .client(2)
        .get(format!("http://credential.virtual.test:{}/", f.origin))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    assert!(f.attempts.try_recv().is_err());
    assert!(f.requests.try_recv().is_err());
    f.manager.shutdown().await;
}

#[tokio::test]
async fn revoking_one_vm_cancels_its_handshake_and_preserves_the_other_vm() {
    let mut f = Fixture::new().await;
    f.register("first-vm", 2, FIRST).await;
    f.register("second-vm", 3, SECOND).await;
    let first = f.get(2);
    let pending = f.attempt().await;
    tokio::time::timeout(Duration::from_secs(5), f.manager.unregister("first-vm"))
        .await
        .unwrap();
    assert!(pending.request.cancel.is_cancelled());
    assert!(
        pending.complete.send(true).is_err(),
        "revoked handshake was still listening for completion"
    );
    let result = first.await.unwrap();
    if let Ok(response) = result {
        // Connector denial can reach the client before cancellation closes its transport.
        assert_eq!(response.status(), 403, "revoked handshake returned HTTP");
    }
    assert!(f.request().await.is_empty());
    let second = f.get(3);
    let pending = f.attempt().await;
    assert_eq!(pending.request.vm, "second-vm");
    pending.complete.send(true).unwrap();
    assert_eq!(second.await.unwrap().unwrap().status(), 200);
    assert!(!f.request().await.is_empty());
    f.manager.shutdown().await;
}
