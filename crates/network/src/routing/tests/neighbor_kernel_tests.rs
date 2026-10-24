use super::{
    super::{Mutation, RecoveryAdmission, Snapshot, recovery::recover_locked, remove_locked},
    foreign_kernel_tests::{output, setup},
};
use serde_json::{Value, json};

const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const TAP: &str = "fm0123456789";
const CHILD: &str = "FIREMAGE_NEIGHBOR_KERNEL_CHILD";

async fn neighbors() -> Value {
    serde_json::from_slice(&output("ip", &["-j", "neigh", "show"]).await).unwrap()
}

#[tokio::test]
#[ignore = "requires private user/network namespaces and iproute2/nftables"]
async fn actual_neighbors_are_repaired_and_retired_by_owned_topology() {
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new("unshare")
            .args(["--user", "--map-root-user", "--net"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "routing::tests::neighbor_kernel_tests::actual_neighbors_are_repaired_and_retired_by_owned_topology", "--ignored", "--nocapture"])
            .env(CHILD, "1").output().unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        print!("{}", String::from_utf8_lossy(&result.stdout));
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let update = setup(root.path()).await;
    output("ip", &["link", "add", "unrelated0", "type", "dummy"]).await;
    output("ip", &["link", "set", "unrelated0", "up"]).await;
    for (family, address, device, state, mac) in [
        ("-4", "198.18.10.2", TAP, "failed", None),
        ("-6", "fd70::2", TAP, "stale", Some("02:00:00:00:00:99")),
        (
            "-4",
            "198.18.10.3",
            TAP,
            "permanent",
            Some("02:00:00:00:00:03"),
        ),
        (
            "-4",
            "198.18.10.2",
            "unrelated0",
            "permanent",
            Some("02:00:00:00:00:99"),
        ),
    ] {
        let mut args = vec![family, "neigh", "replace", address];
        if let Some(mac) = mac {
            args.extend(["lladdr", mac]);
        }
        args.extend(["nud", state, "dev", device]);
        output("ip", &args).await;
    }
    let mut mutation = Mutation::fixture_with_tools(root.path());
    let before = Snapshot::gather(&mutation).await.unwrap();
    let neighbor_before = neighbors().await;
    recover_locked(
        &mut mutation,
        &update,
        &crate::tap_mac(ID).unwrap(),
        RecoveryAdmission::Active,
    )
    .await
    .unwrap();
    let after = Snapshot::gather(&mutation).await.unwrap();
    assert_eq!(after.link(TAP).unwrap().raw, before.link(TAP).unwrap().raw);
    assert_eq!(after.routes, before.routes);
    assert_eq!(after.rules, before.rules);
    assert_eq!(after.tables, before.tables);
    let pinned = neighbors().await;
    for address in ["198.18.10.2", "fd70::2"] {
        let entries: Vec<_> = pinned
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["dst"] == address && entry["dev"] == TAP)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["lladdr"], "02:00:00:00:00:02");
        assert_eq!(entries[0]["state"], json!(["PERMANENT"]));
    }
    for entry in neighbor_before
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["dst"] == "198.18.10.3" || entry["dev"] == "unrelated0")
    {
        assert!(pinned.as_array().unwrap().contains(entry));
    }
    println!(
        "PASS actual production Active recovery: IPv4 FAILED/IPv6 STALE replaced, routes/tag/index and unrelated neighbors retained: {pinned}"
    );
    remove_locked(&mut mutation, &update.routing, ID)
        .await
        .unwrap();
    let retired = neighbors().await;
    assert!(
        retired
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["dev"] != TAP)
    );
    assert!(
        retired
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["dev"] == "unrelated0")
    );
    assert!(
        Snapshot::gather(&mutation)
            .await
            .unwrap()
            .link(TAP)
            .is_none()
    );
    output("ip", &["link", "delete", "unrelated0"]).await;
    assert_eq!(neighbors().await, json!([]));
    println!(
        "PASS actual owned link retirement removes only its neighbors; unrelated device retained until explicit cleanup"
    );
}
