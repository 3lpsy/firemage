#![cfg(test)]
#![allow(unsafe_code)]
use firemage_network::RoutingContext;
use firemage_wire::{NetworkAttachment, NetworkSpec};
use serde_json::{Value, json};

const CHILD: &str = "FIREMAGE_NETWORK_CONTRACT_CHILD";
const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const TAP: &str = "fm0123456789";

#[tokio::test]
#[ignore = "requires a disposable privileged mount/network namespace and iproute2/nftables"]
async fn live_update_fences_foreign_route_failure_and_repairs_before_opening() {
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new("unshare")
            .args(["--mount", "--net", "--propagation", "private"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "live_update_fences_foreign_route_failure_and_repairs_before_opening",
                "--ignored",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    assert_eq!(unsafe { libc::geteuid() }, 0);
    assert!(
        std::process::Command::new("mount")
            .args(["-t", "tmpfs", "-o", "mode=0755", "tmpfs", "/run"])
            .status()
            .unwrap()
            .success()
    );
    let directory = tempfile::tempdir().unwrap();
    let routing = RoutingContext::new(directory.path(), 61822, 100).unwrap();
    let network: NetworkSpec = serde_json::from_value(json!({"name":"jobs", "subnet":"198.18.10.0/24", "gateway":"198.18.10.1", "policy":{"mode":"firemage-only"}})).unwrap();
    let attachment: NetworkAttachment = serde_json::from_value(
        json!({"network":"jobs", "address":"198.18.10.2", "mac":"02:00:00:00:00:02"}),
    )
    .unwrap();
    firemage_network::create_with_ports(&routing, ID, &network, &attachment, &[3128])
        .await
        .unwrap();
    firemage_network::quiesce(&routing, ID).await.unwrap();
    let link = output("ip", &["-j", "link", "show", TAP]).await;
    assert!(link[0]["flags"].as_array().unwrap().contains(&json!("UP")));
    firemage_network::replace_rules(&[firemage_network::RulesReplacement {
        routing: routing.clone(),
        id: ID.into(),
        network: network.clone(),
        attachment: attachment.clone(),
        ports: vec![3128, 5432],
        monitor: None,
    }])
    .await
    .unwrap();
    firemage_network::resume(&routing, ID, &network, &attachment)
        .await
        .unwrap();
    command(
        "ip",
        &[
            "-4",
            "route",
            "replace",
            "198.18.10.2/32",
            "table",
            "61822",
            "proto",
            "4",
            "scope",
            "link",
            "dev",
            TAP,
            "src",
            "198.18.10.1",
            "metric",
            "0",
        ],
    )
    .await;
    let error = firemage_network::resume(&routing, ID, &network, &attachment)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("foreign route"));
    let link = output("ip", &["-j", "link", "show", TAP]).await;
    assert!(link[0]["flags"].as_array().unwrap().contains(&json!("UP")));
    let routes = output("ip", &["-4", "-j", "-N", "route", "show", "table", "61822"]).await;
    assert!(
        routes[0]["protocol"] == 4 || routes[0]["protocol"] == "4",
        "unexpected route protocol: {}",
        routes[0]["protocol"]
    );
    let tables = output("nft", &["-j", "list", "tables"]).await;
    assert!(tables.to_string().contains(&format!("{TAP}pending")));
    command(
        "ip",
        &[
            "-4",
            "route",
            "del",
            "198.18.10.2/32",
            "table",
            "61822",
            "proto",
            "4",
            "scope",
            "link",
            "dev",
            TAP,
            "src",
            "198.18.10.1",
            "metric",
            "0",
        ],
    )
    .await;
    firemage_network::resume(&routing, ID, &network, &attachment)
        .await
        .unwrap();
    let lookup = output(
        "ip",
        &[
            "-4",
            "-j",
            "-N",
            "route",
            "get",
            "198.18.10.2",
            "from",
            "198.18.10.1",
        ],
    )
    .await;
    assert_eq!(lookup[0]["dev"], TAP);
    assert!(
        lookup[0]["table"] == 61822 || lookup[0]["table"] == "61822",
        "unexpected route table: {}",
        lookup[0]["table"]
    );
    firemage_network::remove(&routing, ID).await.unwrap();
    assert!(
        !output("nft", &["-j", "list", "tables"])
            .await
            .to_string()
            .contains("fmrouting61822")
    );
}

async fn output(tool: &str, arguments: &[&str]) -> Value {
    let output = tokio::process::Command::new(tool)
        .args(arguments)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
async fn command(tool: &str, arguments: &[&str]) {
    let output = tokio::process::Command::new(tool)
        .args(arguments)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
