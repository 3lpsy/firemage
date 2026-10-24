use super::*;

fn trust(host: &str, port: u16) -> TrustConfiguration {
    TrustConfiguration::Ssh {
        connection: Some(firemage_wire::OutboundConnection::direct()),
        host: host.into(),
        port,
        mode: firemage_wire::SshTrustMode::Preapproved,
        upstream_proxy_id: None,
    }
}

#[test]
fn ssh_projection_uses_an_exact_authorized_tunnel() {
    let policy: EgressPolicy = serde_json::from_value(serde_json::json!({"tunnels":[
        {"upstream":{"mode":"direct"},"name":"wrong-port","listen_port":2221,"target_host":"git.example.test","target_port":443},
        {"upstream":{"mode":"direct"},"name":"ssh","listen_port":2222,"target_host":"GIT.EXAMPLE.TEST","target_port":22},
        {"upstream":{"mode":"direct"},"name":"different","listen_port":2223,"target_host":"other.example.test","target_port":22}
    ]})).unwrap();
    let gateway = "10.42.0.1".parse().unwrap();
    assert_eq!(
        endpoint(Some(&policy), &trust("git.example.test", 22), gateway, None).unwrap(),
        "10.42.0.1:2222".parse().unwrap()
    );
    assert!(
        endpoint(
            Some(&policy),
            &trust("git.example.test", 2200),
            gateway,
            None
        )
        .is_err()
    );
    assert!(endpoint(None, &trust("git.example.test", 22), gateway, None).is_err());
}

#[test]
fn nonstandard_port_host_ca_keeps_original_host_verification_alias() {
    let key =
        ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap();
    let public = key.public_key().to_openssh().unwrap();
    let config = trust("FORGE.EXAMPLE.TEST", 2222);
    let material = format!("@cert-authority [forge.example.test]:2222 {public}\n");
    assert_eq!(
        known_hosts(&config, &material).unwrap(),
        format!("@cert-authority forge.example.test {public}\n")
    );
    assert!(known_hosts(&trust("different.example.test", 2222), &material).is_err());
}

#[test]
fn trust_probe_and_guest_tunnel_must_use_the_same_upstream_route() {
    let proxy = firemage_egress_policy::UpstreamProxy {
        ca_secret: None,
        udp: None,
        delegated_dns_hosts: Default::default(),
        dns: firemage_egress_policy::DestinationDns::Proxy,
        url: "http://proxy.example.test:3128".into(),
        username: None,
        password: None,
        ca_pem: None,
    };
    let policy: EgressPolicy = serde_json::from_value(serde_json::json!({"tunnels":[{
        "upstream":{"mode":"direct"},"name":"ssh","listen_port":2222,"target_host":"git.example.test","target_port":22
    }]})).unwrap();
    assert!(
        endpoint(
            Some(&policy),
            &trust("git.example.test", 22),
            "10.42.0.1".parse().unwrap(),
            Some(&proxy)
        )
        .is_err()
    );
}

#[test]
fn bracketed_ipv6_trust_uses_one_bare_alias_for_tunnel_and_host_ca() {
    let key =
        ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap();
    let public = key.public_key().to_openssh().unwrap();
    for (port, imported_name) in [(22, "2001:db8::1"), (2222, "[2001:db8::1]:2222")] {
        let trust = trust("[2001:DB8::1]", port);
        let material = format!("@cert-authority {imported_name} {public}\n");
        let alias = host_alias("[2001:DB8::1]");
        assert_eq!(alias, "2001:db8::1");
        assert_eq!(
            known_hosts(&trust, &material).unwrap(),
            format!("@cert-authority {alias} {public}\n")
        );
        let policy: EgressPolicy = serde_json::from_value(serde_json::json!({"tunnels":[{
            "upstream":{"mode":"direct"}, "name":"ipv6-ssh", "listen_port":2223,
            "target_host":"2001:db8::1", "target_port":port
        }]}))
        .unwrap();
        assert_eq!(
            endpoint(Some(&policy), &trust, "10.42.0.1".parse().unwrap(), None).unwrap(),
            "10.42.0.1:2223".parse().unwrap()
        );
    }
}

#[test]
fn normalized_ssh_route_also_compares_destination_dns() {
    let mut proxy: firemage_egress_policy::UpstreamProxy =
        serde_json::from_value(serde_json::json!({
            "url":"http://proxy.example:3128", "dns":"server"
        }))
        .unwrap();
    let policy: EgressPolicy = serde_json::from_value(serde_json::json!({"tunnels":[{
        "name":"ssh", "listen_port":2222, "target_host":"git.example.test", "target_port":22,
        "upstream":{"mode":"inline", "proxy":proxy}
    }]}))
    .unwrap();
    let gateway = "10.42.0.1".parse().unwrap();
    assert!(
        endpoint(
            Some(&policy),
            &trust("git.example.test", 22),
            gateway,
            Some(&proxy)
        )
        .is_ok()
    );
    proxy.dns = firemage_wire::DestinationDns::Proxy;
    assert!(
        endpoint(
            Some(&policy),
            &trust("git.example.test", 22),
            gateway,
            Some(&proxy)
        )
        .is_err()
    );
}
