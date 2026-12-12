use super::*;
use crate::routing::{Mutation, Phase, recovery_fixture};

#[tokio::test]
async fn failed_lock_retires_authority_before_refresh_and_retry() {
    let root = tempfile::tempdir().unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let update = recovery_fixture(root.path(), &id, Some(Phase::Active), false, false);
    remember(&update).unwrap();
    let grant = ServiceConnectionGrant {
        family: firemage_wire::AddressFamily::Ipv4,
        transport: ServiceTransport::Tcp,
        gateway_port: 45000,
        guest_port: 8080,
        socket_mark: 0,
    };
    {
        let mut all = states().lock().unwrap();
        let state = all.get_mut(&id).unwrap();
        state.grants.insert("retired".into(), grant);
        state.grants.insert(
            "live".into(),
            ServiceConnectionGrant {
                gateway_port: 45001,
                ..grant
            },
        );
    }
    let failure = revoke_locked(&id, "retired", false, async {
        anyhow::bail!("injected namespace lock timeout")
    })
    .await
    .unwrap_err();
    assert!(failure.to_string().contains("namespace lock timeout"));

    {
        let _guard = network_lock().lock().await;
        refresh_locked(&id, &Mutation::fixture_with_tools(root.path()))
            .await
            .unwrap();
    }
    let commands = std::fs::read_to_string(root.path().join("commands.jsonl")).unwrap();
    assert!(
        !commands.contains("45000"),
        "retired tuple was renewed: {commands}"
    );
    assert!(commands.contains("45001"), "live tuple lost its renewal");

    // Failed cleanup remains an error on retry, so callers retain the socket until expiry.
    assert!(
        revoke_locked(&id, "retired", false, async {
            anyhow::bail!("still unavailable")
        })
        .await
        .is_err()
    );
    revoke_locked(&id, "retired", false, async {
        Ok(Mutation::fixture_with_tools(root.path()))
    })
    .await
    .unwrap();
    forget(&id).unwrap();
}
