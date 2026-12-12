/// Gateway endpoints of the VM's proxy and tunnel listeners, for the `proxied` flow verdict.
pub fn listeners(
    network: &firemage_wire::NetworkSpec,
    ports: &[u16],
) -> Vec<(std::net::IpAddr, u16)> {
    network
        .gateways()
        .into_iter()
        .flat_map(|gateway| ports.iter().map(move |port| (gateway, *port)))
        .collect()
}
