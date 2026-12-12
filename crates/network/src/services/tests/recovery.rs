use super::*;
use crate::routing::{Mutation, Phase, RecoveryAdmission, recover_locked, recovery_fixture};

#[tokio::test]
async fn verified_readmission_preserves_live_monitoring_and_service_state() {
    for dual in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let mut admission = recovery_fixture(root.path(), &id, Some(Phase::Active), dual, false);
        admission.monitor = Some(crate::MonitorRules {
            group: None,
            rate: 2000,
        });
        let mut live = admission.clone();
        live.monitor = Some(crate::MonitorRules {
            group: Some(4096),
            rate: 128,
        });
        live.network.policy = NetworkPolicy::Isolated;
        live.ports.push(2222);
        remember(&live).unwrap();
        let grant = ServiceConnectionGrant {
            family: firemage_wire::AddressFamily::Ipv4,
            transport: ServiceTransport::Tcp,
            gateway_port: 45000,
            guest_port: 8080,
            socket_mark: 0,
        };
        let counters = BTreeMap::from([(
            "denied".into(),
            crate::Counter {
                packets: 11,
                bytes: 880,
            },
        )]);
        {
            let mut states = states().lock().unwrap();
            let state = states.get_mut(&id).unwrap();
            state.grants.insert("lease".into(), grant);
            state.broker_ports.push(39022);
            state.counters = counters.clone();
        }
        let mut mutation = Mutation::fixture_with_tools(root.path());
        recover_locked(
            &mut mutation,
            &admission,
            &crate::tap_mac(&id).unwrap(),
            RecoveryAdmission::Active,
        )
        .await
        .unwrap();
        let retained = states().lock().unwrap()[&id].clone();
        assert_eq!(retained.context.monitor, live.monitor);
        assert_eq!(retained.context.ports, live.ports);
        assert_eq!(
            serde_json::to_value(&retained.context.network.policy).unwrap(),
            serde_json::to_value(&live.network.policy).unwrap()
        );
        assert_eq!(retained.grants, BTreeMap::from([("lease".into(), grant)]));
        assert_eq!(retained.broker_ports, [39022]);
        assert_eq!(retained.counters, counters);
        let netdev = render(&id, rules(&retained.context)).unwrap();
        let grants = retained.grants.values().copied().collect::<Vec<_>>();
        let services =
            crate::udp_guard::rules(&retained.context, &grants, &retained.broker_ports).unwrap();
        let icmp =
            crate::icmp_guard::rules(&retained.context, &grants, &retained.broker_ports).unwrap();
        for rules in [&netdev, &services]
            .into_iter()
            .chain(dual.then_some(&icmp))
        {
            assert!(rules.contains("group 4096 snaplen"), "{rules}");
            assert!(rules.contains("limit rate 128/second"), "{rules}");
        }
        assert!(netdev.contains("39022"));
        if dual {
            assert!(services.contains("39022"));
            assert!(icmp.contains("39022"));
        } else {
            assert!(!icmp.contains("chain"));
        }
        assert!(netdev.contains("tcp . 45000 . 8080 timeout 30s"));
        assert!(!netdev.contains("2222"));
        live.monitor = None;
        remember(&live).unwrap();
        assert!(!is_monitored(&id).unwrap());
        let changed = states().lock().unwrap()[&id].clone();
        assert_eq!(changed.grants, retained.grants);
        assert_eq!(changed.broker_ports, retained.broker_ports);
        assert_eq!(changed.counters, retained.counters);
        assert!(
            !render(&id, rules(&changed.context))
                .unwrap()
                .contains("log group")
        );
        forget(&id).unwrap();
    }
}
