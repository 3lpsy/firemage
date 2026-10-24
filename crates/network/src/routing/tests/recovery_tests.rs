use super::super::{Mutation, Phase, RecoveryAdmission, Snapshot, Tag, recovery::recover_locked};
use crate::{RoutingContext, RulesReplacement};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, path::Path};

const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const TAP: &str = "fm0123456789";

pub(super) fn fixture(
    root: &Path,
    phase: Option<Phase>,
    dual: bool,
    missing: bool,
) -> RulesReplacement {
    fixture_with_id(root, ID, phase, dual, missing)
}

pub(crate) fn fixture_with_id(
    root: &Path,
    id: &str,
    phase: Option<Phase>,
    dual: bool,
    missing: bool,
) -> RulesReplacement {
    let (tap, _) = crate::identifiers(id).unwrap();
    let tap = tap.as_str();
    let mut network = json!({"name":"recovery","subnet":"198.18.10.0/24","gateway":"198.18.10.1","policy":{"mode":"firemage-only"}});
    let mut attachment =
        json!({"network":"recovery","address":"198.18.10.2","mac":"02:00:00:00:00:02"});
    if dual {
        network["subnet6"] = json!("fd70::/64");
        network["gateway6"] = json!("fd70::1");
        attachment["address6"] = json!("fd70::2");
    }
    let update = RulesReplacement {
        routing: RoutingContext::new(root, 61822, 100).unwrap(),
        id: id.into(),
        network: serde_json::from_value(network).unwrap(),
        attachment: serde_json::from_value(attachment).unwrap(),
        ports: vec![3128],
        monitor: None,
    };
    let mut tag = Tag::new(
        id,
        &update.routing,
        update.network.identity(&update.attachment).unwrap(),
    )
    .unwrap();
    tag.phase = phase.unwrap_or(Phase::Adopting);
    let legacy = phase.is_none() || phase == Some(Phase::Adopting);
    let mut tables = vec![
        json!({"family":"inet","name":update.routing.marker_name(),"comment":update.routing.marker_comment()}),
    ];
    for (family, name) in [
        ("netdev", tap.into()),
        ("inet", format!("{tap}services")),
        ("inet", format!("{tap}icmp")),
    ] {
        let mut table = json!({"family":family,"name":name});
        if phase.is_some() {
            table["comment"] = json!(tag.table_comment());
        }
        tables.push(table);
    }
    let mut routes: [Vec<Value>; 2] = Default::default();
    let mut rules: [Vec<Value>; 2] = Default::default();
    let mut addresses = vec![];
    for pair in tag.identity.pairs() {
        let family = usize::from(pair.is_ipv6());
        addresses.push(
            json!({"local":pair.gateway().to_string(),"prefixlen":if family == 1 {128} else {32}}),
        );
        if legacy {
            routes[family].push(json!({"dst":pair.guest().to_string(),"table":254,"dev":tap,"protocol":3,"metric":if family == 1 {1024} else {0},"scope":if family == 1 {"global"} else {"link"}}));
        } else if !missing {
            rules[family].push(json!({"priority":100,"src":"all","table":61822,"protocol":242}));
            let unreachable = phase == Some(Phase::Fenced);
            let mut route = json!({"dst":pair.guest().to_string(),"table":61822,"protocol":242,"metric":if family==1 {1024} else {0},"scope":if unreachable || family == 1 {"global"} else {"link"}});
            if unreachable {
                route["type"] = json!("unreachable");
            } else {
                route["dev"] = json!(tap);
                route["prefsrc"] = json!(pair.gateway().to_string());
            }
            routes[family].push(route);
        }
    }
    let legacy_rules = crate::rules_monitored(
        tap,
        tap,
        &update.network,
        &update.attachment,
        &update.ports,
        None,
    )
    .unwrap()
        + &crate::udp_guard::rules(&update, &[], &[]).unwrap()
        + &crate::icmp_guard::rules(&update, &[], &[]).unwrap();
    let state = json!({"link":{"ifname":tap,"ifindex":9,"ifalias":if phase.is_some() {tag.encode().unwrap()} else {String::new()},"address":crate::tap_mac(id).unwrap(),"flags":["UP"],"linkinfo":{"info_kind":"tun","info_data":{"type":"tap"}}},"tables":tables,"routes":routes,"rules":rules,"addresses":[{"ifindex":9,"addr_info":addresses}],"legacy_rules":legacy_rules});
    std::fs::write(root.join("state.json"), state.to_string()).unwrap();
    for name in ["ip", "nft"] {
        let path = root.join(name);
        std::fs::write(&path, include_str!("recovery_fixture.py")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    update
}

#[tokio::test]
async fn route_repair_keeps_gate_closed_when_policy_table_is_missing() {
    for dual in [false, true] {
        for suffix in ["", "services", "icmp"] {
            let root = tempfile::tempdir().unwrap();
            let id = uuid::Uuid::new_v4().to_string();
            let update = fixture_with_id(root.path(), &id, Some(Phase::Active), dual, true);
            let (tap, base) = crate::identifiers(&id).unwrap();
            let path = root.path().join("state.json");
            let mut state: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            state["tables"]
                .as_array_mut()
                .unwrap()
                .retain(|table| table["name"] != format!("{base}{suffix}"));
            std::fs::write(&path, state.to_string()).unwrap();
            let mut mutation = Mutation::fixture_with_tools(root.path());
            let error = recover_locked(
                &mut mutation,
                &update,
                &crate::tap_mac(&id).unwrap(),
                RecoveryAdmission::Active,
            )
            .await
            .unwrap_err();
            assert!(
                error.to_string().contains("missing firewall table"),
                "{error:#}"
            );
            let snapshot = Snapshot::gather(&mutation).await.unwrap();
            assert_eq!(
                snapshot.link(&tap).unwrap().tag.as_ref().unwrap().phase,
                Phase::Fenced
            );
            assert!(
                snapshot
                    .table("netdev", &format!("{base}pending"))
                    .is_some()
            );
            let commands = std::fs::read_to_string(root.path().join("commands.jsonl")).unwrap();
            assert!(!commands.contains(&format!("delete table netdev {base}pending")));
            crate::services::forget(&id);
        }
    }
}

#[tokio::test]
async fn pending_admission_retains_gate_and_unreachable_routes_through_every_owned_phase() {
    for phase in [
        Phase::Creating,
        Phase::Active,
        Phase::Fencing,
        Phase::Fenced,
        Phase::Removing,
    ] {
        for missing in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let update = fixture(root.path(), Some(phase), true, missing);
            let mut mutation = Mutation::fixture_with_tools(root.path());
            let result = recover_locked(
                &mut mutation,
                &update,
                &crate::tap_mac(ID).unwrap(),
                RecoveryAdmission::PendingRepair,
            )
            .await;
            let snapshot = Snapshot::gather(&mutation).await.unwrap();
            assert!(snapshot.table("netdev", &format!("{TAP}pending")).is_some());
            assert_eq!(snapshot.link(TAP).unwrap().raw["flags"], json!([]));
            assert_no_open(root.path());
            assert_no_link_up(root.path());
            for line in std::fs::read_to_string(root.path().join("commands.jsonl"))
                .unwrap()
                .lines()
            {
                let command: Value = serde_json::from_str(line).unwrap();
                assert!(!command[1].as_array().unwrap().contains(&json!("neigh")));
            }
            if phase == Phase::Removing {
                assert!(result.unwrap_err().to_string().contains("Removing"));
                assert_eq!(
                    snapshot.link(TAP).unwrap().tag.as_ref().unwrap().phase,
                    Phase::Removing
                );
                // Runtime quarantine invokes suspension after rejecting Removing admission.
                super::super::suspend_locked(&mutation, &update.routing, ID)
                    .await
                    .unwrap();
                let fenced = Snapshot::gather(&mutation).await.unwrap();
                assert_eq!(
                    fenced.link(TAP).unwrap().tag.as_ref().unwrap().phase,
                    Phase::Removing
                );
                for admission in [RecoveryAdmission::Active, RecoveryAdmission::PendingRepair] {
                    assert!(
                        recover_locked(
                            &mut mutation,
                            &update,
                            &crate::tap_mac(ID).unwrap(),
                            admission
                        )
                        .await
                        .unwrap_err()
                        .to_string()
                        .contains("Removing")
                    );
                }
                for family in 0..2 {
                    assert_eq!(fenced.routes[family].len(), 1);
                    assert_eq!(fenced.routes[family][0]["type"], "unreachable");
                }
                assert_no_open(root.path());
                assert_no_link_up(root.path());
            } else {
                result.unwrap();
                assert_eq!(
                    snapshot.link(TAP).unwrap().tag.as_ref().unwrap().phase,
                    Phase::Fenced
                );
                for family in 0..2 {
                    assert_eq!(snapshot.routes[family].len(), 1);
                    assert_eq!(snapshot.routes[family][0]["type"], "unreachable");
                    assert_eq!(snapshot.rules[family].len(), 1);
                }
                // Repeated readmission cannot open a fenced pending guest.
                recover_locked(
                    &mut mutation,
                    &update,
                    &crate::tap_mac(ID).unwrap(),
                    RecoveryAdmission::PendingRepair,
                )
                .await
                .unwrap();
                assert_no_open(root.path());
                assert_no_link_up(root.path());
            }
        }
    }
}

#[tokio::test]
async fn pending_legacy_migration_keeps_its_gate_after_strict_proof_and_main_route_retirement() {
    for phase in [None, Some(Phase::Adopting)] {
        let root = tempfile::tempdir().unwrap();
        let update = fixture(root.path(), phase, false, false);
        let mut mutation = Mutation::fixture_with_tools(root.path());
        recover_locked(
            &mut mutation,
            &update,
            &crate::tap_mac(ID).unwrap(),
            RecoveryAdmission::PendingRepair,
        )
        .await
        .unwrap();
        let snapshot = Snapshot::gather(&mutation).await.unwrap();
        assert_eq!(
            snapshot.link(TAP).unwrap().tag.as_ref().unwrap().phase,
            Phase::Fenced
        );
        assert_eq!(snapshot.link(TAP).unwrap().raw["flags"], json!([]));
        assert!(snapshot.table("netdev", &format!("{TAP}pending")).is_some());
        assert_eq!(snapshot.routes[0].len(), 1);
        assert_eq!(snapshot.routes[0][0]["type"], "unreachable");
        assert_eq!(snapshot.routes[0][0]["table"], 61822);
        assert_no_open(root.path());
        crate::services::forget(ID);
    }
}

fn assert_no_open(root: &Path) {
    let commands = std::fs::read_to_string(root.join("commands.jsonl")).unwrap();
    for line in commands.lines() {
        let command: Value = serde_json::from_str(line).unwrap();
        assert!(
            !command[2]
                .as_str()
                .unwrap_or_default()
                .contains(&format!("delete table netdev {TAP}pending")),
            "gate opened before proxy restoration: {command}"
        );
    }
}

fn assert_no_link_up(root: &Path) {
    for line in std::fs::read_to_string(root.join("commands.jsonl"))
        .unwrap()
        .lines()
    {
        let command: Value = serde_json::from_str(line).unwrap();
        assert!(
            !(command[0] == "ip"
                && command[1][0] == "link"
                && command[1].as_array().unwrap().last() == Some(&json!("up"))),
            "pending tagged TAP enabled: {command}"
        );
    }
}

#[tokio::test]
async fn cold_recovery_restores_broker_context_only_after_verified_active_admission() {
    for phase in [None, Some(Phase::Active)] {
        for outcome in ["active", "pending", "foreign"] {
            let root = tempfile::tempdir().unwrap();
            let id = uuid::Uuid::new_v4().to_string();
            let update = fixture_with_id(root.path(), &id, phase, phase.is_some(), false);
            let mut mutation = Mutation::fixture_with_tools(root.path());
            if outcome == "foreign" {
                let path = root.path().join("state.json");
                let mut state: Value =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                state["link"]["linkinfo"]["info_kind"] = json!("bridge");
                std::fs::write(path, state.to_string()).unwrap();
            }
            let admission = if outcome == "pending" {
                RecoveryAdmission::PendingRepair
            } else {
                RecoveryAdmission::Active
            };
            let recovered = recover_locked(
                &mut mutation,
                &update,
                &crate::tap_mac(&id).unwrap(),
                admission,
            )
            .await;
            assert_eq!(
                recovered.is_ok(),
                outcome != "foreign",
                "{outcome}: {recovered:?}"
            );
            let broker =
                crate::services::replace_broker_ports_locked(&id, vec![39022], &mutation).await;
            if outcome == "active" {
                broker.unwrap();
                let commands = std::fs::read_to_string(root.path().join("commands.jsonl")).unwrap();
                assert!(
                    commands.lines().any(|line| {
                        let command: Value = serde_json::from_str(line).unwrap();
                        command[2].as_str().is_some_and(|script| {
                            script.contains("tcp dport { 39022 } accept comment \"broker-out\"")
                        })
                    }),
                    "recovered context did not publish broker firewall rules"
                );
            } else {
                assert!(
                    broker
                        .unwrap_err()
                        .to_string()
                        .contains("broker network is not active")
                );
            }
            crate::services::forget(&id);
        }
    }
}

#[tokio::test]
async fn pending_admission_refuses_foreign_installation_before_mutation() {
    let root = tempfile::tempdir().unwrap();
    let update = fixture(root.path(), Some(Phase::Active), true, false);
    let path = root.path().join("state.json");
    let mut state: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut tag = Tag::parse(state["link"]["ifalias"].as_str().unwrap()).unwrap();
    tag.context.installation.inode += 1;
    state["link"]["ifalias"] = json!(tag.encode().unwrap());
    std::fs::write(&path, state.to_string()).unwrap();
    let mut mutation = Mutation::fixture_with_tools(root.path());
    let error = recover_locked(
        &mut mutation,
        &update,
        &crate::tap_mac(ID).unwrap(),
        RecoveryAdmission::PendingRepair,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("foreign TAP"));
    let current: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(current, state);
    for line in std::fs::read_to_string(root.path().join("commands.jsonl"))
        .unwrap()
        .lines()
    {
        let command: Value = serde_json::from_str(line).unwrap();
        assert!(command[2].is_null());
        assert!(
            command[1]
                .as_array()
                .unwrap()
                .iter()
                .any(|arg| arg == "show" || arg == "list")
        );
    }
}
