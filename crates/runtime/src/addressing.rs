use crate::Runtime;
use firemage_wire::{NetworkAttachment, NetworkSpec, VmSpec};
use std::{
    collections::BTreeSet,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

impl Runtime {
    pub(crate) async fn address_reservations(
        &self,
        except: Option<&str>,
    ) -> anyhow::Result<(BTreeSet<IpAddr>, BTreeSet<String>)> {
        let except_tap = except
            .map(firemage_network::identifiers)
            .transpose()?
            .map(|names| names.0);
        let mut addresses = firemage_network::host_addresses(except_tap.as_deref())?;
        let mut macs = BTreeSet::new();
        for row in firemage_queries::vms(&self.db, None).await? {
            if Some(row.id.as_str()) == except {
                continue;
            }
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if let Some(net) = spec.network {
                addresses.extend(net.addresses());
                macs.extend(net.mac.map(|mac| mac.to_ascii_lowercase()));
            }
        }
        for row in firemage_queries::all_networks(&self.db).await? {
            let net: NetworkSpec = serde_json::from_str(&row.spec)?;
            addresses.extend(net.gateways());
            addresses.extend(net.policy.host_addresses());
            if let Some(subnet) = net.subnet {
                addresses.extend([IpAddr::V4(subnet.network()), IpAddr::V4(subnet.broadcast())]);
            }
            if let Some(subnet) = net.subnet6 {
                addresses.insert(subnet.network().into());
            }
        }
        Ok((addresses, macs))
    }

    pub async fn suggest_network_address(
        &self,
        owner: &str,
        name: &str,
        except: Option<&str>,
    ) -> anyhow::Result<NetworkAttachment> {
        if let Some(id) = except {
            firemage_queries::vm(&self.db, owner, id).await?;
        }
        let _guard = self.lock("networks").await;
        let row = firemage_queries::network(&self.db, owner, name).await?;
        let net: NetworkSpec = serde_json::from_str(&row.spec)?;
        net.validate()?;
        let (reserved, macs) = self.address_reservations(except).await?;
        let mut attachment = NetworkAttachment::unassigned(row.id);
        crate::network_identity::fill(&net, &mut attachment, &reserved, &macs)?;
        Ok(attachment)
    }

    pub(crate) async fn ensure_network_address_available(
        &self,
        owner: &str,
        attachment: &NetworkAttachment,
        except: Option<&str>,
    ) -> anyhow::Result<()> {
        if let Some(id) = except {
            firemage_queries::vm(&self.db, owner, id).await?;
        }
        let row = firemage_queries::network(&self.db, owner, &attachment.network).await?;
        let net: NetworkSpec = serde_json::from_str(&row.spec)?;
        let identity = net.identity(attachment)?;
        let (reserved, macs) = self.address_reservations(except).await?;
        anyhow::ensure!(
            identity
                .pairs()
                .iter()
                .all(|pair| !reserved.contains(&pair.guest())),
            "guest IP is outside the subnet, reserved, or already assigned to a VM or host interface"
        );
        anyhow::ensure!(
            !macs.contains(&attachment.mac()?.to_ascii_lowercase()),
            "MAC address is already assigned to a VM"
        );
        Ok(())
    }
}

fn gap(
    first: u128,
    last: u128,
    preferred: u128,
    reserved: impl Iterator<Item = u128>,
) -> Option<u128> {
    let reserved: BTreeSet<_> = reserved
        .filter(|value| *value >= first && *value <= last)
        .collect();
    let find = |start: u128, end: u128| {
        if start > end {
            return None;
        }
        let mut candidate = start;
        for value in reserved.range(start..=end) {
            if candidate < *value {
                return Some(candidate);
            }
            candidate = candidate.checked_add(1)?;
        }
        (candidate <= end).then_some(candidate)
    };
    let preferred = preferred.clamp(first, last);
    find(preferred, last).or_else(|| preferred.checked_sub(1).and_then(|end| find(first, end)))
}
pub(crate) fn suggest_address(net: &NetworkSpec, reserved: &BTreeSet<IpAddr>) -> Option<Ipv4Addr> {
    let subnet = net.subnet?;
    let gateway = net.gateway?;
    let first = u128::from(u32::from(subnet.network())) + 1;
    let last = u128::from(u32::from(subnet.broadcast())) - 1;
    let selected = gap(
        first,
        last,
        u128::from(u32::from(gateway)) + 1,
        reserved
            .iter()
            .chain(std::iter::once(&IpAddr::V4(gateway)))
            .filter_map(|ip| match ip {
                IpAddr::V4(ip) => Some(u128::from(u32::from(*ip))),
                _ => None,
            }),
    )?;
    Some(Ipv4Addr::from(u32::try_from(selected).ok()?))
}
pub(crate) fn suggest_address6(net: &NetworkSpec, reserved: &BTreeSet<IpAddr>) -> Option<Ipv6Addr> {
    let subnet = net.subnet6?;
    let gateway = net.gateway6?;
    let first = u128::from(subnet.network()).checked_add(1)?;
    let last = u128::from(subnet.network()) | (u128::MAX >> subnet.prefix_len());
    gap(
        first,
        last,
        u128::from(gateway).saturating_add(1),
        reserved
            .iter()
            .chain(std::iter::once(&IpAddr::V6(gateway)))
            .filter_map(|ip| match ip {
                IpAddr::V6(ip) => Some(u128::from(*ip)),
                _ => None,
            }),
    )
    .map(Ipv6Addr::from)
}

#[cfg(test)]
#[path = "tests/addressing_tests.rs"]
mod tests;
