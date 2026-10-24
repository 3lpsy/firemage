use super::super::{Mutation, Phase, RecoveryAdmission, Snapshot, Tag};
use super::recovery_tests::fixture;
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, path::Path};

const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const TAP: &str = "fm0123456789";
const CHILD: &str = "FIREMAGE_FOREIGN_ROUTE_KERNEL_CHILD";

pub(super) async fn output(tool: &str, args: &[&str]) -> Vec<u8> {
    let result = tokio::process::Command::new(tool)
        .args(args)
        .output()
        .await
        .unwrap();
    assert!(
        result.status.success(),
        "{tool} {args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}
async fn routes(ipv6: bool, table: &str) -> Value {
    serde_json::from_slice(
        &output(
            "ip",
            &[
                if ipv6 { "-6" } else { "-4" },
                "-j",
                "-N",
                "route",
                "show",
                "table",
                table,
            ],
        )
        .await,
    )
    .unwrap()
}

pub(super) async fn setup(root: &Path) -> crate::RulesReplacement {
    let update = fixture(root, Some(Phase::Active), true, false);
    let state: Value =
        serde_json::from_slice(&std::fs::read(root.join("state.json")).unwrap()).unwrap();
    let tag = Tag::parse(state["link"]["ifalias"].as_str().unwrap()).unwrap();
    for tool in ["ip", "nft"] {
        let path = root.join(tool);
        std::fs::write(&path, include_str!("foreign_kernel_fixture.py")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    output("ip", &["link", "add", TAP, "type", "dummy"]).await;
    output(
        "ip",
        &[
            "link",
            "set",
            "dev",
            TAP,
            "address",
            &crate::tap_mac(ID).unwrap(),
        ],
    )
    .await;
    output(
        "ip",
        &["link", "set", "dev", TAP, "alias", &tag.encode().unwrap()],
    )
    .await;
    output("ip", &["link", "set", "dev", TAP, "up"]).await;
    output(
        "ip",
        &["-4", "address", "add", "198.18.10.1/32", "dev", TAP],
    )
    .await;
    output(
        "ip",
        &["-6", "address", "add", "fd70::1/128", "dev", TAP, "nodad"],
    )
    .await;
    for ipv6 in [false, true] {
        let pair = tag.identity.for_ipv6(ipv6).unwrap();
        output(
            "ip",
            &[
                if ipv6 { "-6" } else { "-4" },
                "route",
                "add",
                &pair.guest().to_string(),
                "table",
                "61822",
                "proto",
                "242",
                "metric",
                if ipv6 { "1024" } else { "0" },
                "dev",
                TAP,
                "src",
                &pair.gateway().to_string(),
            ],
        )
        .await;
        output(
            "ip",
            &[
                if ipv6 { "-6" } else { "-4" },
                "rule",
                "add",
                "priority",
                "100",
                "lookup",
                "61822",
                "protocol",
                "242",
            ],
        )
        .await;
    }
    output(
        "nft",
        &[
            "add",
            "table",
            "inet",
            &tag.context.marker_name(),
            "{",
            "comment",
            &format!("\"{}\"", tag.context.marker_comment()),
            ";",
            "}",
        ],
    )
    .await;
    update
}

async fn assert_retained(mutation: &Mutation, ipv6: bool, table: &str, before: &Value) {
    assert_eq!(&routes(ipv6, table).await, before);
    let snapshot = Snapshot::gather(mutation).await.unwrap();
    let link = snapshot.link(TAP).unwrap();
    assert!(link.raw["flags"].as_array().unwrap().contains(&json!("UP")));
    let tag = link.tag.as_ref().unwrap();
    super::super::traffic_gate::ensure_existing(mutation, &snapshot, tag, TAP, TAP)
        .await
        .unwrap();
    assert!(snapshot.table("netdev", &format!("{TAP}pending")).is_some());
}

#[tokio::test]
#[ignore = "requires private user/network namespaces and iproute2/nftables"]
async fn actual_foreign_routes_survive_all_production_down_paths() {
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new("unshare")
            .args(["--user", "--map-root-user", "--net"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "routing::tests::foreign_kernel_tests::actual_foreign_routes_survive_all_production_down_paths", "--ignored", "--nocapture"])
            .env(CHILD, "1").output().unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    for ipv6 in [false, true] {
        for managed in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let update = setup(root.path()).await;
            let family = if ipv6 { "-6" } else { "-4" };
            let table = if managed { "61822" } else { "53001" };
            let destination = match (ipv6, managed) {
                (false, false) => "198.18.251.99/32",
                (false, true) => "198.18.10.2/32",
                (true, false) => "fd70::99/128",
                (true, true) => "fd70::2/128",
            };
            let metric = if ipv6 { "1024" } else { "0" };
            let args = [
                family,
                "route",
                "replace",
                destination,
                "table",
                table,
                "proto",
                "4",
                "metric",
                metric,
                "dev",
                TAP,
            ];
            output("ip", &args).await;
            let before = routes(ipv6, table).await;
            let mut mutation = Mutation::fixture_with_tools(root.path());
            assert!(
                super::super::suspend_locked(&mutation, &update.routing, ID)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("foreign route")
            );
            assert_retained(&mutation, ipv6, table, &before).await;
            assert!(
                super::super::remove_locked(&mut mutation, &update.routing, ID)
                    .await
                    .is_err()
            );
            assert_retained(&mutation, ipv6, table, &before).await;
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
                assert_retained(&mutation, ipv6, table, &before).await;
            }
            let mut deletion = args;
            deletion[2] = "del";
            output("ip", &deletion).await;
            super::super::remove_locked(&mut mutation, &update.routing, ID)
                .await
                .unwrap();
            assert!(
                Snapshot::gather(&mutation)
                    .await
                    .unwrap()
                    .link(TAP)
                    .is_none()
            );
            assert_eq!(routes(false, "61822").await, json!([]));
            assert_eq!(routes(true, "61822").await, json!([]));
            println!(
                "PASS actual foreign route: IPv{} {} preserved until explicit removal",
                if ipv6 { 6 } else { 4 },
                table
            );
        }
    }
}
