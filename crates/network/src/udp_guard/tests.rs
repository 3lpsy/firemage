use super::*;
#[test]
fn socket_is_pinned_before_mark_check_and_failed_lookup_has_explicit_drop() {
    let output = entry(
        "192.0.2.1".parse().unwrap(),
        "192.0.2.2".parse().unwrap(),
        &ServiceConnectionGrant {
            family: firemage_network_types::AddressFamily::Ipv4,
            transport: ServiceTransport::Udp,
            gateway_port: 40000,
            guest_port: 40001,
            socket_mark: 42,
        },
    );
    assert!(output.contains(
        "udp sport 40001 udp dport 40000 tproxy ip to 192.0.2.1:40000 socket mark 42 accept;"
    ));
    assert!(output.ends_with("udp sport 40001 udp dport 40000 goto denied_out;\n"));
    assert!(!output.contains("timeout"));
}
