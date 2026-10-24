use firemage_egress_policy::{EgressPolicy, TcpTunnel, TunnelDestination};
use serde_json::json;

#[test]
fn destinations_preserve_tcp_wire_shape_and_reject_ambiguous_or_host_capabilities() {
    for input in [
        json!({"name":"db", "listen_port":15432, "target_host":"unix", "target_port":1234,"allowed_ips":[]}),
        json!({"name":"device", "listen_port":27015, "target_unix":"1234","allowed_ips":[]}),
    ] {
        let tunnel: TcpTunnel = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(serde_json::to_value(&tunnel).unwrap(), input);
        let encoded = toml::to_string(&tunnel).unwrap();
        assert_eq!(toml::from_str::<TcpTunnel>(&encoded).unwrap(), tunnel);
    }
    for fields in [
        json!({"target_host":"host"}),
        json!({"target_port":12}),
        json!({"target_unix":"test", "target_host":"host", "target_port":12}),
        json!({"target_unix":"/run/test"}),
        json!({"target_unix":""}),
        json!({"target_unix":"test", "path":"/run/test"}),
        json!({"target_unix":"test", "uid":1000}),
    ] {
        let mut value = json!({"name":"device", "listen_port":27015});
        value
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        assert!(serde_json::from_value::<TcpTunnel>(value).is_err());
    }
}

#[test]
fn unix_tunnels_never_select_ip_or_proxy_routes() {
    let mut policy: EgressPolicy = serde_json::from_value(json!({"tunnels":[{
        "name":"device", "listen_port":27015, "target_unix":"device"
    }]}))
    .unwrap();
    assert!(matches!(
        policy.tunnels[0].destination,
        TunnelDestination::Unix { .. }
    ));
    policy.validate().unwrap();
    for route in [
        json!({"mode":"default"}),
        json!({"mode":"proxy","proxy":"a"}),
        json!({"mode":"inline","proxy":{"url":"http://localhost:8080"}}),
    ] {
        policy.tunnels[0].upstream = Some(serde_json::from_value(route).unwrap());
        assert!(policy.validate().is_err());
    }
    policy.tunnels[0].upstream = Some(firemage_egress_policy::UpstreamRoute::Direct);
    policy.validate().unwrap();
    policy.tunnels[0]
        .allowed_ips
        .push("127.0.0.0/8".parse().unwrap());
    assert!(policy.validate().is_err());
}
