use super::*;
use serde_json::{Value, json};
use std::{collections::BTreeSet, os::unix::fs::PermissionsExt, path::Path};

const ID: &str = "11111111-2222-4333-8444-999999999984";
const CHILD: &str = "FIREMAGE_GUARD_REPLACEMENT_CHILD";

fn update() -> RulesReplacement {
    let mut update = context(
        ID,
        Some(crate::MonitorRules {
            group: None,
            rate: 100,
        }),
    );
    update.network.subnet6 = Some("fd77:13::/64".parse().unwrap());
    update.network.gateway6 = Some("fd77:13::1".parse().unwrap());
    update.attachment.address6 = Some("fd77:13::2".parse().unwrap());
    update.network.policy = NetworkPolicy::FiremageOnly;
    update.ports = vec![3128];
    update
}

#[test]
fn replacement_requires_exact_generated_prefixes_and_preserves_other_tables() {
    let update = update();
    let (_, table) = crate::identifiers(ID).unwrap();
    let guards = crate::udp_guard::rules(&update, &[], &[]).unwrap()
        + &crate::icmp_guard::rules(&update, &[], &[]).unwrap();
    let unrelated = "add table inet foreignservices\nflush table inet foreignservices\n";
    let reset = replacement_guard_rules(ID, &(guards.clone() + unrelated)).unwrap();
    assert!(reset.ends_with(unrelated));
    assert_eq!(reset.matches("delete table inet").count(), 2);
    for suffix in ["services", "icmp"] {
        let prefix = format!("add table inet {table}{suffix}\nflush table inet {table}{suffix}\n");
        for changed in [
            guards.replace(&prefix, ""),
            guards.clone() + &prefix,
            guards.replace(&prefix, &prefix.replace("flush table", "delete table")),
            guards.replace(&prefix, &prefix.replace("inet", "netdev")),
        ] {
            assert!(replacement_guard_rules(ID, &changed).is_err());
        }
    }
    assert!(replacement_guard_rules("invalid\nid", &guards).is_err());
    assert!(!guards.contains("delete table"));
}

// Only topology inspection is mocked; both production update paths execute real kernel nft transactions.
#[tokio::test]
#[ignore = "requires user/network namespaces and nftables TCP/UDP socket support"]
async fn guard_updates_replace_current_leases_and_preserve_counter_offsets() {
    if std::env::var_os(CHILD).is_none() {
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            tokio::process::Command::new("unshare")
                .args(["--user", "--map-root-user", "--net"])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", "services::tests::guard_replacement_tests::guard_updates_replace_current_leases_and_preserve_counter_offsets", "--ignored", "--nocapture"])
                .env(CHILD, "1")
                .kill_on_drop(true)
                .output(),
        ).await.unwrap().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let mut update = update();
    update.routing = crate::RoutingContext::new(directory.path(), 61822, 100).unwrap();
    let tag = crate::routing::Tag::new(
        ID,
        &update.routing,
        update.network.identity(&update.attachment).unwrap(),
    )
    .unwrap();
    let (tap, table) = crate::identifiers(ID).unwrap();
    install_tools(directory.path(), &tap, &tag);
    let mutation = crate::routing::Mutation::fixture_with_tools(directory.path());
    let initial =
        crate::routing::ownership::tagged_rules(&(rules(&update) + &guard(&update).unwrap()), &tag)
            .unwrap();
    mutation.nft(&(initial + "add table inet foreignservices { comment \"operator\"; }\nadd set inet foreignservices untouched { type inet_service; elements = { 12345 } }\n")).await.unwrap();
    remember(&update);
    states().lock().unwrap().get_mut(ID).unwrap().broker_ports = vec![19000];
    let tcp = ServiceConnectionGrant {
        family: firemage_wire::AddressFamily::Ipv6,
        transport: ServiceTransport::Tcp,
        gateway_port: 10080,
        guest_port: 40000,
        socket_mark: 0,
    };
    let udp = ServiceConnectionGrant {
        family: firemage_wire::AddressFamily::Ipv6,
        transport: ServiceTransport::Udp,
        gateway_port: 10081,
        guest_port: 40001,
        socket_mark: 42,
    };
    states()
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .grants
        .insert("tcp".into(), tcp);
    crate::live::replace_rules_locked(std::slice::from_ref(&update), &mutation)
        .await
        .unwrap();
    assert_leases(&mutation, &table, &[tcp]).await;
    mutation.nft(&format!("add rule inet {table}icmp denied_out counter packets 3 bytes 192 drop comment \"guard-receipt\"\n")).await.unwrap();
    states()
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .grants
        .insert("udp".into(), udp);
    refresh::refresh_locked(ID, &mutation).await.unwrap();
    assert_leases(&mutation, &table, &[tcp, udp]).await;
    assert_eq!(
        counter_offset(ID)["guard-receipt"],
        crate::Counter {
            packets: 3,
            bytes: 192
        }
    );
    states()
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .grants
        .remove("tcp");
    refresh::refresh_locked(ID, &mutation).await.unwrap();
    assert_leases(&mutation, &table, &[udp]).await;
    refresh::refresh_locked(ID, &mutation).await.unwrap();
    assert_leases(&mutation, &table, &[udp]).await;
    let banked = counter_offset(ID);
    mutation.nft(&format!("add rule inet {table}icmp denied_out counter packets 4 bytes 256 drop comment \"guard-receipt\"\n")).await.unwrap();
    std::fs::write(directory.path().join("reject-write"), "").unwrap();
    assert!(refresh::refresh_locked(ID, &mutation).await.is_err());
    assert_eq!(counter_offset(ID), banked);
    assert_leases(&mutation, &table, &[udp]).await;
    std::fs::remove_file(directory.path().join("reject-write")).unwrap();
    refresh::refresh_locked(ID, &mutation).await.unwrap();
    for suffix in ["services", "icmp"] {
        mutation
            .nft(&format!(
                "delete table inet {table}{suffix}\nadd table inet {table}{suffix} {{ comment \"foreign\"; }}\nadd set inet {table}{suffix} foreign_tuple {{ type inet_service; elements = {{ 12346 }} }}\n"
            ))
            .await
            .unwrap();
        let before = listing(&mutation).await;
        assert!(
            crate::live::replace_rules_locked(std::slice::from_ref(&update), &mutation)
                .await
                .is_err()
        );
        assert!(refresh::refresh_locked(ID, &mutation).await.is_err());
        assert_eq!(listing(&mutation).await, before);
        let restore = replacement_guard_rules(ID, &guard(&update).unwrap()).unwrap();
        mutation
            .nft(&crate::routing::ownership::tagged_rules(&restore, &tag).unwrap())
            .await
            .unwrap();
    }
    states().lock().unwrap().get_mut(ID).unwrap().grants.clear();
    crate::live::replace_rules_locked(std::slice::from_ref(&update), &mutation)
        .await
        .unwrap();
    assert_leases(&mutation, &table, &[]).await;
    assert_eq!(
        counter_offset(ID)["guard-receipt"],
        crate::Counter {
            packets: 7,
            bytes: 448
        }
    );
    for policy in [NetworkPolicy::Unrestricted, NetworkPolicy::FiremageOnly] {
        update.network.policy = policy;
        crate::live::replace_rules_locked(std::slice::from_ref(&update), &mutation)
            .await
            .unwrap();
        assert_leases(&mutation, &table, &[]).await;
        let text = String::from_utf8(
            mutation
                .output(
                    "nft",
                    &[
                        "--stateless",
                        "--numeric",
                        "list",
                        "table",
                        "inet",
                        &format!("{table}icmp"),
                    ],
                    None,
                )
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(text.contains("19000"));
        assert_eq!(
            text.contains("3128"),
            matches!(update.network.policy, NetworkPolicy::FiremageOnly)
        );
    }
    let unrelated = listing(&mutation).await;
    assert!(
        unrelated["nftables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["set"]["table"] == "foreignservices"
                && row["set"]["elem"] == json!([12345]))
    );
    states()
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .broker_ports
        .clear();
    // A fresh IPv4 guard render must also discard the previous IPv6 set schemas.
    update.network.subnet6 = None;
    update.network.gateway6 = None;
    update.attachment.address6 = None;
    let guards = replacement_guard_rules(
        ID,
        &(crate::udp_guard::rules(&update, &[], &[]).unwrap()
            + &crate::icmp_guard::rules(&update, &[], &[]).unwrap()),
    )
    .unwrap();
    mutation
        .nft(&crate::routing::ownership::tagged_rules(&guards, &tag).unwrap())
        .await
        .unwrap();
    assert!(
        !listing(&mutation).await["nftables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["set"]["table"].as_str().is_some_and(|name| name
                == format!("{table}icmp")
                || name == format!("{table}services")))
    );
    forget(ID);
}

async fn listing(mutation: &crate::routing::Mutation) -> Value {
    let mut value = mutation
        .json(
            "nft",
            &["--json", "--stateless", "--numeric", "list", "ruleset"],
        )
        .await
        .unwrap();
    strip_expiration(&mut value);
    value
}

fn strip_expiration(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("expires");
            for value in fields.values_mut() {
                strip_expiration(value);
            }
        }
        Value::Array(values) => {
            for value in values {
                strip_expiration(value);
            }
        }
        _ => {}
    }
}

async fn assert_leases(
    mutation: &crate::routing::Mutation,
    table: &str,
    grants: &[ServiceConnectionGrant],
) {
    let value = listing(mutation).await;
    for (suffix, set, reverse) in [
        ("services", "leases_in6", false),
        ("services", "leases_out6", true),
        ("icmp", "leases6", false),
    ] {
        let found = value["nftables"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row.get("set"))
            .find(|row| row["table"] == format!("{table}{suffix}") && row["name"] == set)
            .unwrap();
        let actual = found["elem"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|element| {
                let tuple = element["elem"]["val"]["concat"].as_array().unwrap();
                (
                    tuple[0].as_u64().unwrap(),
                    tuple[1].as_u64().unwrap(),
                    tuple[2].as_u64().unwrap(),
                )
            })
            .collect::<BTreeSet<_>>();
        let expected = grants
            .iter()
            .flat_map(|grant| {
                let proto = if grant.transport == ServiceTransport::Tcp {
                    6
                } else {
                    17
                };
                let tuple = if reverse {
                    (proto, grant.guest_port as u64, grant.gateway_port as u64)
                } else {
                    (proto, grant.gateway_port as u64, grant.guest_port as u64)
                };
                if suffix == "icmp" {
                    vec![tuple, (tuple.0, tuple.2, tuple.1)]
                } else {
                    vec![tuple]
                }
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected, "{suffix}/{set}");
    }
}

fn install_tools(directory: &Path, tap: &str, tag: &crate::routing::Tag) {
    std::fs::write(directory.join("links.json"), json!([{"ifname":tap,"ifindex":9,"ifalias":tag.encode().unwrap(),"linkinfo":{"info_kind":"tun","info_data":{"type":"tap"}}}]).to_string()).unwrap();
    std::fs::write(directory.join("tap"), tap).unwrap();
    for name in ["ip", "nft"] {
        let path = directory.join(name);
        std::fs::write(&path, TOOL).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

const TOOL: &str = r#"#!/usr/bin/python3
import os, pathlib, subprocess, sys
root = pathlib.Path(__file__).parent
args = sys.argv[1:]
if pathlib.Path(__file__).name == 'ip':
    assert 'show' in args, args
    print((root / 'links.json').read_text() if args[-2:] == ['link', 'show'] else '[]')
elif args == ['-f', '-']:
    text = sys.stdin.read()
    if (root / 'reject-write').exists():
        sys.exit(1)
    text = text.replace('"' + (root / 'tap').read_text() + '"', '"lo"')
    sys.exit(subprocess.run(['/usr/bin/nft', *args], input=text, text=True).returncode)
else:
    os.execv('/usr/bin/nft', ['nft', *args])
"#;
