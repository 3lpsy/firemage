use ipnet::IpNet;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone)]
pub struct Gateway {
    pub value: String,
    automatic: bool,
    ipv6: bool,
}

impl Gateway {
    pub fn new(existing: Option<&str>, subnet: &str) -> Self {
        let ipv6 = subnet.contains(':');
        Self {
            value: existing
                .map(str::to_owned)
                .or_else(|| suggest(subnet, ipv6))
                .unwrap_or_default(),
            automatic: existing.is_none(),
            ipv6,
        }
    }

    pub fn update_subnet(&mut self, subnet: &str) {
        if self.automatic
            && let Some(suggestion) = suggest(subnet, self.ipv6)
        {
            self.value = suggestion;
        }
    }

    pub fn edit(&mut self, value: String) {
        self.value = value;
        self.automatic = false;
    }
}

fn suggest(subnet: &str, ipv6: bool) -> Option<String> {
    match subnet.parse::<IpNet>().ok()? {
        IpNet::V4(network) if !ipv6 && network.prefix_len() <= 30 => {
            Some(Ipv4Addr::from(u32::from(network.network()).checked_add(1)?).to_string())
        }
        IpNet::V6(network) if ipv6 && network.prefix_len() <= 126 => {
            Some(Ipv6Addr::from(u128::from(network.network()).checked_add(1)?).to_string())
        }
        _ => None,
    }
}
