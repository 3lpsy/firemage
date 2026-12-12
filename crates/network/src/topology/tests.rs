#![allow(unsafe_code)]
use firemage_wire::{NetworkAttachment, NetworkSpec};
use serde_json::{Value, json};

const CHILD: &str = "FIREMAGE_TOPOLOGY_NAMESPACE_CHILD";

#[tokio::test]
#[ignore = "requires unshare user/network namespaces, iproute2 and nft kernel support"]
async fn real_kernel_ipv4_routes_survive_setup_and_resume() {
    kernel_topology(
        "real_kernel_ipv4_routes_survive_setup_and_resume",
        &[(true, false)],
    )
    .await;
}

#[tokio::test]
#[ignore = "requires network namespaces with writable IPv6 sysctls, iproute2 and nft support"]
async fn real_kernel_routes_and_neighbors_survive_setup_and_resume() {
    kernel_topology(
        "real_kernel_routes_and_neighbors_survive_setup_and_resume",
        &[(true, false), (false, true), (true, true)],
    )
    .await;
}

async fn kernel_topology(name: &str, families: &[(bool, bool)]) {
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new("unshare")
            .args(["--mount", "--net", "--propagation", "private"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("topology::tests::{name}"),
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
    assert_eq!(
        unsafe { libc::geteuid() },
        0,
        "the protected routing fixture requires a disposable privileged namespace"
    );
    let mounted = std::process::Command::new("mount")
        .args(["-t", "tmpfs", "-o", "mode=0755", "tmpfs", "/run"])
        .status()
        .unwrap();
    assert!(mounted.success());
    let directory = tempfile::tempdir().unwrap();
    let context = crate::RoutingContext::new(directory.path(), 61822, 100).unwrap();
    for &(ipv4, ipv6) in families {
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        let (tap, table) = crate::identifiers(id).unwrap();
        let mut network = json!({"name":"routes", "policy":{"mode":"isolated"}});
        let mut attachment = json!({"network":"routes", "mac":"02:00:00:00:00:02"});
        if ipv4 {
            network["subnet"] = json!("198.18.10.0/24");
            network["gateway"] = json!("198.18.10.1");
            attachment["address"] = json!("198.18.10.2");
        }
        if ipv6 {
            network["subnet6"] = json!("fd70::/64");
            network["gateway6"] = json!("fd70::1");
            attachment["address6"] = json!("fd70::2");
        }
        let network: NetworkSpec = serde_json::from_value(network).unwrap();
        let attachment: NetworkAttachment = serde_json::from_value(attachment).unwrap();
        crate::create(&context, id, &network, &attachment)
            .await
            .unwrap();
        ensure_topology(&tap, &network, &attachment).await;
        crate::quiesce(&context, id).await.unwrap();
        crate::suspend(&context, id).await.unwrap();
        crate::resume(&context, id, &network, &attachment)
            .await
            .unwrap();
        ensure_topology(&tap, &network, &attachment).await;
        let tables = output("nft", &["-j", "list", "tables"]).await;
        assert!(!tables.to_string().contains(&format!("{table}pending")));
        crate::remove(&context, id).await.unwrap();
    }
}

async fn ensure_topology(tap: &str, network: &NetworkSpec, attachment: &NetworkAttachment) {
    let links = output("ip", &["-j", "link", "show", "dev", tap]).await;
    assert!(links[0]["flags"].as_array().unwrap().contains(&json!("UP")));
    for pair in network.identity(attachment).unwrap().pairs() {
        let family = if pair.is_ipv6() { "-6" } else { "-4" };
        let routes = output(
            "ip",
            &[
                "-j",
                "-N",
                family,
                "route",
                "get",
                &pair.guest().to_string(),
            ],
        )
        .await;
        assert_eq!(routes[0]["dev"], tap);
        assert!(
            routes[0]["table"] == 61822 || routes[0]["table"] == "61822",
            "unexpected route table: {}",
            routes[0]["table"]
        );
        let addresses = output("ip", &["-j", family, "address", "show", "dev", tap]).await;
        assert!(
            addresses[0]["addr_info"]
                .as_array()
                .unwrap()
                .iter()
                .any(|address| address["local"] == pair.gateway().to_string()
                    && address["prefixlen"] == if pair.is_ipv6() { 128 } else { 32 })
        );
        let neighbors = output("ip", &["-j", family, "neigh", "show", "dev", tap]).await;
        assert!(neighbors.as_array().unwrap().iter().any(|neighbor| {
            neighbor["dst"] == pair.guest().to_string()
                && neighbor["lladdr"] == attachment.mac().unwrap()
                && neighbor["state"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("PERMANENT"))
        }));
    }
}

async fn output(tool: &str, arguments: &[&str]) -> Value {
    let output = tokio::process::Command::new(tool)
        .args(arguments)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{} {arguments:?}: {}",
        tool,
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[tokio::test]
async fn a_missing_host_target_is_a_host_failure() {
    let spec: NetworkSpec = serde_json::from_value(json!({
        "name": "host-only", "policy": {"mode": "host-only", "address": "192.0.2.1"}
    }))
    .unwrap();
    let error = crate::ensure_host_targets(&spec).await.unwrap_err();
    assert_eq!(
        crate::HostUnavailable::of(&error),
        Some(crate::HostUnavailable::Target)
    );
}
