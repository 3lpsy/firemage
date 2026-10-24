use super::{
    super::{Mutation, Phase, RecoveryAdmission, Tag, recovery::recover_locked},
    recovery_tests::fixture,
};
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
fn tag(state: &Value) -> Tag {
    Tag::parse(state["link"]["ifalias"].as_str().unwrap()).unwrap()
}
fn replacements(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(root.join("commands.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|command| {
            command[0] == "ip" && command[1][1] == "neigh" && command[1][2] == "replace"
        })
        .collect()
}
fn assert_pinned(state: &Value, ipv6: bool) {
    let wanted = if ipv6 { "fd70::2" } else { "198.18.10.2" };
    let rows: Vec<_> = state["neighbors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["dev"] == TAP && row["dst"] == wanted)
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["lladdr"], "02:00:00:00:00:02");
    assert_eq!(rows[0]["state"], json!(["PERMANENT"]));
}

#[tokio::test]
async fn healthy_active_recovery_pins_exact_neighbors_without_resetting_topology() {
    let root = tempfile::tempdir().unwrap();
    let update = fixture(root.path(), Some(Phase::Active), true, false);
    let mut before = state(root.path());
    let unrelated = json!({"family":0,"dev":"foreign0","dst":"198.18.10.2",
        "lladdr":"02:00:00:00:00:99","state":["REACHABLE"]});
    let other = json!({"family":0,"dev":TAP,"dst":"198.18.10.3",
        "lladdr":"02:00:00:00:00:03","state":["PERMANENT"]});
    before["neighbors"] = json!([
        {"family":0,"dev":TAP,"dst":"198.18.10.2","state":["FAILED"]},
        {"family":1,"dev":TAP,"dst":"fd70::2","lladdr":"02:00:00:00:00:99","state":["STALE"]},
        unrelated, other]);
    save(root.path(), &before);
    recover_locked(
        &mut Mutation::fixture_with_tools(root.path()),
        &update,
        &crate::tap_mac(ID).unwrap(),
        RecoveryAdmission::Active,
    )
    .await
    .unwrap();
    let after = state(root.path());
    for key in ["link", "routes", "rules", "tables", "addresses"] {
        assert_eq!(after[key], before[key], "{key} changed");
    }
    assert_pinned(&after, false);
    assert_pinned(&after, true);
    assert!(after["neighbors"].as_array().unwrap().contains(&unrelated));
    assert!(after["neighbors"].as_array().unwrap().contains(&other));
    assert_eq!(replacements(root.path()).len(), 2);
}

#[tokio::test]
async fn repaired_ipv4_routing_pins_neighbor_before_the_gate_reopens() {
    let root = tempfile::tempdir().unwrap();
    let update = fixture(root.path(), Some(Phase::Creating), false, true);
    let mut initial = state(root.path());
    initial["neighbors"] = json!([{"family":0,"dev":TAP,"dst":"198.18.10.2","state":["FAILED"]}]);
    save(root.path(), &initial);
    recover_locked(
        &mut Mutation::fixture_with_tools(root.path()),
        &update,
        &crate::tap_mac(ID).unwrap(),
        RecoveryAdmission::Active,
    )
    .await
    .unwrap();
    let current = state(root.path());
    assert_pinned(&current, false);
    assert_eq!(current["link"]["ifindex"], initial["link"]["ifindex"]);
    assert_eq!(tag(&current).phase, Phase::Active);
    assert_eq!(current["routes"][0][0]["dev"], TAP);
    assert_eq!(current["routes"][0][0]["prefsrc"], "198.18.10.1");
    let commands: Vec<Value> = std::fs::read_to_string(root.path().join("commands.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let neighbor = commands
        .iter()
        .position(|command| command[1][1] == "neigh")
        .unwrap();
    let route = commands
        .iter()
        .position(|command| command[1][1] == "route" && command[1][2] == "add")
        .unwrap();
    let open = commands
        .iter()
        .position(|command| {
            command[2]
                .as_str()
                .unwrap_or_default()
                .contains(&format!("delete table netdev {TAP}pending"))
        })
        .unwrap();
    assert!(neighbor < route && route < open);
}

#[tokio::test]
async fn neighbor_mutation_refuses_changed_authority_and_invalid_identity() {
    for case in [
        "untagged", "owner", "phase", "index", "type", "identity", "mac", "removing",
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut update = fixture(root.path(), Some(Phase::Active), true, false);
        let mut current = state(root.path());
        current["neighbors"] = json!([]);
        let mut expected = tag(&current);
        match case {
            "untagged" => current["link"]["ifalias"] = json!(""),
            "owner" => {
                let mut other = expected.clone();
                other.context.installation.inode += 1;
                current["link"]["ifalias"] = json!(other.encode().unwrap());
            }
            "phase" => {
                let mut other = expected.clone();
                other.phase = Phase::Creating;
                current["link"]["ifalias"] = json!(other.encode().unwrap());
            }
            "index" => current["link"]["ifindex"] = json!(10),
            "type" => current["link"]["linkinfo"]["info_kind"] = json!("dummy"),
            "identity" => update.attachment.address = Some("198.18.10.3".parse().unwrap()),
            "mac" => update.attachment.mac = Some("01:00:00:00:00:02".into()),
            "removing" => expected.phase = Phase::Removing,
            _ => unreachable!(),
        }
        save(root.path(), &current);
        assert!(
            crate::topology::ensure_guest_neighbors(
                &Mutation::fixture_with_tools(root.path()),
                &expected,
                9,
                &update.network,
                &update.attachment
            )
            .await
            .is_err(),
            "{case}"
        );
        assert_eq!(state(root.path()), current, "{case}");
        assert!(replacements(root.path()).is_empty(), "{case}");
    }
}

#[tokio::test]
async fn neighbor_authority_is_fresh_for_each_family() {
    for index_change in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let update = fixture(root.path(), Some(Phase::Active), true, false);
        let mut current = state(root.path());
        let expected = tag(&current);
        current["neighbors"] = json!([]);
        current["change_after_neighbor"] = if index_change {
            json!({"ifindex":10})
        } else {
            let mut changed = expected.clone();
            changed.phase = Phase::Creating;
            json!({"ifalias":changed.encode().unwrap()})
        };
        save(root.path(), &current);
        assert!(
            crate::topology::ensure_guest_neighbors(
                &Mutation::fixture_with_tools(root.path()),
                &expected,
                9,
                &update.network,
                &update.attachment
            )
            .await
            .is_err()
        );
        let after = state(root.path());
        assert_pinned(&after, false);
        assert_eq!(after["neighbors"].as_array().unwrap().len(), 1);
        assert_eq!(replacements(root.path()).len(), 1);
    }
}

#[tokio::test]
async fn neighbor_failure_fences_active_recovery_before_admission() {
    let root = tempfile::tempdir().unwrap();
    let update = fixture(root.path(), Some(Phase::Active), false, false);
    let mut before = state(root.path());
    before["neighbors"] = json!([]);
    before["fail_neighbor"] = json!(true);
    save(root.path(), &before);
    assert!(
        recover_locked(
            &mut Mutation::fixture_with_tools(root.path()),
            &update,
            &crate::tap_mac(ID).unwrap(),
            RecoveryAdmission::Active
        )
        .await
        .is_err()
    );
    let after = state(root.path());
    assert_eq!(tag(&after).phase, Phase::Fenced);
    assert_eq!(after["link"]["flags"], json!([]));
    assert_eq!(after["routes"][0][0]["type"], "unreachable");
    assert!(
        after["tables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|table| table["name"] == format!("{TAP}pending"))
    );
    assert_eq!(after["neighbors"], json!([]));
    assert_eq!(replacements(root.path()).len(), 1);
    assert!(
        !std::fs::read_to_string(root.path().join("commands.jsonl"))
            .unwrap()
            .contains(&format!("delete table netdev {TAP}pending"))
    );
}
