use firemage_wire::{VmAction, VmSpec, VmState};

#[path = "refresh_fixture.rs"]
mod fixture;
use fixture::Fixture;

#[tokio::test]
async fn explicit_refresh_awaits_listener_reconciliation_without_changing_observation() {
    let mut fixture = Fixture::new().await;
    for periodic in [false, true] {
        let observed = if periodic {
            fixture.runtime.refresh_observed(fixture.row.clone()).await
        } else {
            fixture.runtime.refresh(fixture.row.clone()).await
        }
        .unwrap();
        assert_eq!(observed.state, "running");
        assert_eq!(observed.error.as_deref(), Some("unrelated diagnostic"));
        assert!(
            fixture
                .runtime
                .services
                .blocked_vms
                .lock()
                .unwrap()
                .contains(&fixture.row.id)
        );
        assert!(fixture.runtime.services.errors.lock().await.is_empty());
    }
    // Real reconciliation must report the foreign listener's bind refusal before success.
    let error = fixture
        .runtime
        .action(&fixture.row.owner_id, &fixture.row.id, VmAction::Refresh)
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::AddrInUse
    );
    assert!(
        !fixture
            .runtime
            .services
            .blocked_vms
            .lock()
            .unwrap()
            .contains(&fixture.row.id)
    );
    assert!(
        fixture
            .runtime
            .services
            .errors
            .lock()
            .await
            .contains_key(&fixture.map.id)
    );
    assert!(fixture.runtime.services.maps.lock().await.is_empty());
    fixture.ensure_preserved().await;
    fixture.close().await;
}

#[tokio::test]
async fn explicit_refresh_fences_failed_fresh_nic_proof_without_admitting_services() {
    let mut fixture = Fixture::new().await;
    std::fs::write(&fixture.config, b"{\"network-interfaces\":[]}").unwrap();
    let error = fixture
        .runtime
        .ensure_recovered_network_identity(&fixture.row)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("managed VMM NIC differs"));
    let observed = fixture
        .runtime
        .action(&fixture.row.owner_id, &fixture.row.id, VmAction::Refresh)
        .await
        .unwrap();
    // With no actual TAP to fence, quarantine must stop the verified disposable VMM.
    assert_eq!(observed.state, VmState::Stopped);
    let status = tokio::time::timeout(std::time::Duration::from_secs(3), fixture.child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(!status.success());
    assert!(fixture.runtime.egress_pending(&fixture.row.id).exists());
    assert!(
        fixture
            .runtime
            .services
            .blocked_vms
            .lock()
            .unwrap()
            .contains(&fixture.row.id)
    );
    assert!(fixture.runtime.services.errors.lock().await.is_empty());
    assert!(fixture.runtime.services.maps.lock().await.is_empty());
    fixture.ensure_listener_preserved();
    fixture.close().await;
}

#[tokio::test]
async fn explicit_refresh_preserves_incomplete_live_update_without_admitting_services() {
    let mut fixture = Fixture::new().await;
    let spec: VmSpec = serde_json::from_str(&fixture.row.spec).unwrap();
    let mut journal = fixture
        .runtime
        .new_update_journal(&fixture.row, &spec, &spec, vec![])
        .await
        .unwrap();
    journal.before = "0".repeat(64);
    journal.after = "1".repeat(64);
    fixture.runtime.save_update_journal(&journal).unwrap();
    let observed = fixture
        .runtime
        .action(&fixture.row.owner_id, &fixture.row.id, VmAction::Refresh)
        .await
        .unwrap();
    assert_eq!(observed.state, VmState::Running);
    assert!(
        observed
            .error
            .as_deref()
            .unwrap()
            .contains("Live update incomplete")
    );
    assert!(
        fixture
            .runtime
            .update_journal(&fixture.row.id)
            .unwrap()
            .is_some()
    );
    assert!(
        fixture
            .runtime
            .services
            .blocked_vms
            .lock()
            .unwrap()
            .contains(&fixture.row.id)
    );
    assert!(fixture.runtime.services.errors.lock().await.is_empty());
    assert!(fixture.runtime.services.maps.lock().await.is_empty());
    fixture.ensure_preserved().await;
    fixture.close().await;
}
