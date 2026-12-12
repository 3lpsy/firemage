use super::tls_fixture::{self as tls, Connector, Origin};
use super::{FIRST, SECOND};
use firemage_egress_proxy::EgressManager;
use firemage_test_support::reserve_port;
use std::sync::Arc;

#[tokio::test]
async fn composed_first_allow_presents_only_its_selected_client_certificate() {
    let (ca, identities) = tls::identities();
    let mut origin = Origin::new(Some(ca)).await;
    let dir = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(dir.path())
        .await
        .unwrap()
        .with_client_identities(Arc::new(Connector::new(
            &origin,
            [(FIRST, &identities[0]), (SECOND, &identities[1])],
        )))
        .unwrap();
    let port = reserve_port();
    let policies = [FIRST, SECOND].map(|identity| {
        tls::policy(
            &origin.ca_pem,
            vec![tls::rule(origin.port, "/", Some(identity))],
        )
    });
    for order in [[0, 1], [1, 0]] {
        tls::register(
            &manager,
            port,
            order.map(|index| policies[index].clone()).into(),
        )
        .await;
        let response = tls::client(&manager, port)
            .get(format!(
                "https://credential.virtual.test:{}/private",
                origin.port
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            origin.peer().await,
            identities[order[0]].certificate.as_ref()
        );
        assert!(
            origin.peers.try_recv().is_err(),
            "one request must open only one selected TLS identity"
        );
        manager.unregister("vm").await;
    }
    manager.shutdown().await;
}

#[tokio::test]
async fn composed_policy_ca_trust_does_not_leak_to_another_policy() {
    let mut first = Origin::new(None).await;
    let mut second = Origin::new(None).await;
    let dir = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(dir.path()).await.unwrap();
    let port = reserve_port();
    let mut policies = vec![
        tls::policy(&first.ca_pem, vec![tls::rule(first.port, "/first", None)]),
        tls::policy(
            &second.ca_pem,
            vec![
                tls::rule(second.port, "/second", None),
                tls::rule(first.port, "/wrong-trust", None),
            ],
        ),
    ];
    tls::register(&manager, port, policies.clone()).await;
    let client = tls::client(&manager, port);
    for (origin, path) in [(&mut first, "/first"), (&mut second, "/second")] {
        let response = client
            .get(format!(
                "https://credential.virtual.test:{}{path}",
                origin.port
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(origin.peer().await.is_empty());
    }
    let response = client
        .get(format!(
            "https://credential.virtual.test:{}/wrong-trust",
            first.port
        ))
        .send()
        .await
        .unwrap();
    assert!(
        !response.status().is_success(),
        "a later policy must not inherit another policy's private CA"
    );
    assert!(
        first.peers.try_recv().is_err(),
        "untrusted TLS must not deliver HTTP"
    );
    manager.unregister("vm").await;
    policies[1].http.as_mut().unwrap().upstream_ca_pem = Some(first.ca_pem.clone());
    tls::register(&manager, port, policies).await;
    let response = tls::client(&manager, port)
        .get(format!(
            "https://credential.virtual.test:{}/wrong-trust",
            first.port
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        200,
        "the same route succeeds with its own policy's CA corrected"
    );
    assert!(first.peer().await.is_empty());
    manager.shutdown().await;
}
