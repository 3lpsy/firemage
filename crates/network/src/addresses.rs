use std::{collections::BTreeSet, net::IpAddr};

/// Fresh host identities; an inspection error must never make an address appear free.
pub fn host_addresses(except_interface: Option<&str>) -> anyhow::Result<BTreeSet<IpAddr>> {
    Ok(nix::ifaddrs::getifaddrs()?
        .filter(|interface| Some(interface.interface_name.as_str()) != except_interface)
        .filter_map(|interface| interface.address)
        .filter_map(|address| {
            address
                .as_sockaddr_in()
                .map(|v4| IpAddr::V4(v4.ip()))
                .or_else(|| address.as_sockaddr_in6().map(|v6| IpAddr::V6(v6.ip())))
        })
        .map(|address| address.to_canonical())
        .collect())
}

pub fn ensure_host_identity(
    identity: &firemage_network_types::NetworkIdentity,
    except: Option<&str>,
) -> anyhow::Result<()> {
    let host = host_addresses(except)?;
    anyhow::ensure!(
        identity
            .pairs()
            .iter()
            .all(|pair| !host.contains(&pair.guest())),
        "guest address is already assigned to a host interface"
    );
    Ok(())
}
