use super::super::{Mutation, Phase, RecoveryAdmission, Snapshot, Tag};
use super::recovery_tests::fixture;
use serde_json::{Value, json};
use std::path::Path;

const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const TAP: &str = "fm0123456789";

fn state(root: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(root.join("state.json")).unwrap()).unwrap()
}
fn save(root: &Path, state: &Value) {
    std::fs::write(root.join("state.json"), state.to_string()).unwrap();
}
fn assert_preserved(root: &Path, routes: &Value, phase: Option<Phase>) {
    let current = state(root);
    assert_eq!(&current["routes"], routes);
    assert_eq!(current["link"]["flags"], json!(["UP"]));
    if let Some(phase) = phase {
        assert_eq!(
            Tag::parse(current["link"]["ifalias"].as_str().unwrap())
                .unwrap()
                .phase,
            phase
        );
    }
    assert!(
        current["tables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|table| table["family"] == "netdev" && table["name"] == format!("{TAP}pending"))
    );
    for line in std::fs::read_to_string(root.join("commands.jsonl"))
        .unwrap()
        .lines()
    {
        let command: Value = serde_json::from_str(line).unwrap();
        assert!(
            !(command[0] == "ip"
                && command[1][0] == "link"
                && (command[1][1] == "delete"
                    || command[1]
                        .as_array()
                        .unwrap()
                        .last()
                        .and_then(Value::as_str)
                        == Some("down")))
        );
        assert!(
            !command[2]
                .as_str()
                .unwrap_or_default()
                .contains(&format!("delete table netdev {TAP}pending"))
        );
    }
}

async fn retained_references(ipv6: bool) {
    for reference in ["dev", "nexthops", "multipath", "managed"] {
        let root = tempfile::tempdir().unwrap();
        let update = fixture(root.path(), Some(Phase::Active), true, false);
        let mut current = state(root.path());
        let family = usize::from(ipv6);
        let mut foreign = json!({"dst":if ipv6 {"fd70::99/128"} else {"198.18.251.99/32"},
            "table":53001,"protocol":4,"flags":[]});
        if reference == "managed" {
            foreign = current["routes"][family][0].clone();
            foreign["protocol"] = json!(4);
            current["routes"][family] = json!([]);
        } else if reference == "dev" {
            foreign["dev"] = json!(TAP);
        } else {
            foreign[reference] = json!([{"dev":TAP,"weight":1}]);
        }
        current["routes"][family]
            .as_array_mut()
            .unwrap()
            .push(foreign);
        let routes = current["routes"].clone();
        save(root.path(), &current);
        let mut mutation = Mutation::fixture_with_tools(root.path());
        let error = super::super::suspend_locked(&mutation, &update.routing, ID)
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("foreign route"), "{error:#}");
        assert_preserved(root.path(), &routes, Some(Phase::Fencing));
        assert!(
            super::super::remove_locked(&mut mutation, &update.routing, ID)
                .await
                .is_err()
        );
        assert_preserved(root.path(), &routes, Some(Phase::Removing));
        for admission in [RecoveryAdmission::Active, RecoveryAdmission::PendingRepair] {
            assert!(
                super::super::recovery::recover_locked(
                    &mut mutation,
                    &update,
                    &crate::tap_mac(ID).unwrap(),
                    admission
                )
                .await
                .is_err()
            );
            assert_preserved(root.path(), &routes, Some(Phase::Removing));
        }
        // Only the operator removes the foreign row; the original owned cleanup can then finish.
        let mut current = state(root.path());
        current["routes"][family].as_array_mut().unwrap().pop();
        save(root.path(), &current);
        super::super::remove_locked(&mut mutation, &update.routing, ID)
            .await
            .unwrap();
        let final_state = Snapshot::gather(&mutation).await.unwrap();
        assert!(final_state.link(TAP).is_none());
        assert!(final_state.routes.iter().all(Vec::is_empty));
        assert!(final_state.rules.iter().all(Vec::is_empty));
        assert!(final_state.tables.is_empty());
    }
}

#[tokio::test]
async fn ipv4_foreign_references_survive_suspend_remove_and_recovery() {
    retained_references(false).await;
}
#[tokio::test]
async fn ipv6_foreign_references_survive_suspend_remove_and_recovery() {
    retained_references(true).await;
}

#[tokio::test]
async fn unrelated_device_routes_do_not_block_owned_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let update = fixture(root.path(), Some(Phase::Active), true, false);
    let mut current = state(root.path());
    let foreign = json!({"dst":"198.18.251.99/32","table":53001,"protocol":4,"dev":"unrelated"});
    current["routes"][0]
        .as_array_mut()
        .unwrap()
        .push(foreign.clone());
    save(root.path(), &current);
    let mut mutation = Mutation::fixture_with_tools(root.path());
    super::super::suspend_locked(&mutation, &update.routing, ID)
        .await
        .unwrap();
    super::super::remove_locked(&mut mutation, &update.routing, ID)
        .await
        .unwrap();
    assert_eq!(state(root.path())["routes"][0], json!([foreign]));
}

#[tokio::test]
async fn failed_untagged_adoption_retains_gate_and_new_foreign_route_without_down() {
    let root = tempfile::tempdir().unwrap();
    let update = fixture(root.path(), None, false, false);
    let mut current = state(root.path());
    let foreign = json!({"dst":"198.18.251.99/32","table":53001,"protocol":4,"dev":TAP});
    current["fail_alias_with_foreign"] = foreign.clone();
    save(root.path(), &current);
    let mut mutation = Mutation::fixture_with_tools(root.path());
    let error = super::super::legacy::adopt(
        &mut mutation,
        &update,
        &crate::tap_mac(ID).unwrap(),
        RecoveryAdmission::Active,
    )
    .await
    .unwrap_err();
    assert!(format!("{error:#}").contains("alias mutation failed"));
    let mut routes = current["routes"].clone();
    routes[0].as_array_mut().unwrap().push(foreign);
    assert_preserved(root.path(), &routes, None);
}
