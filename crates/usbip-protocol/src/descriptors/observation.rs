use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use super::{ActiveLayout, DescriptorLayout, TransferType};

/// A host-cached active endpoint. Omit EP0 and use the OUT address for bidirectional control endpoints.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointObservation {
    pub interface: u8,
    pub address: u8,
    pub transfer_type: TransferType,
}

/// Read from the pinned host device's cached sysfs state, after independently revalidating its identity.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutObservation {
    pub configuration: u8,
    pub alternates: Vec<(u8, u8)>,
    pub endpoints: Vec<EndpointObservation>,
}

impl DescriptorLayout {
    pub fn expected_layout(
        &self,
        configuration: u8,
        alternates: &[(u8, u8)],
    ) -> Result<LayoutObservation> {
        self.activate(configuration, alternates)?.observation()
    }
}

impl ActiveLayout {
    pub(crate) fn observation(&self) -> Result<LayoutObservation> {
        Ok(LayoutObservation {
            configuration: self.configuration,
            alternates: self
                .alternates
                .iter()
                .map(|(&number, &alternate)| (number, alternate))
                .collect(),
            endpoints: self
                .endpoints
                .iter()
                .filter(|(address, endpoint)| {
                    endpoint.transfer_type != TransferType::Control || *address & 0x80 == 0
                })
                .map(|(&address, endpoint)| {
                    Ok(EndpointObservation {
                        interface: endpoint.interface.ok_or_else(|| {
                            anyhow::anyhow!("active USB endpoint lacks an interface")
                        })?,
                        address,
                        transfer_type: endpoint.transfer_type,
                    })
                })
                .collect::<Result<_>>()?,
        })
    }
}

impl LayoutObservation {
    pub(crate) fn ensure_bounds(&self) -> Result<()> {
        ensure!(
            self.alternates.len() <= 255 && self.endpoints.len() <= 30,
            "host USB layout observation exceeds limits"
        );
        Ok(())
    }

    pub(crate) fn ensure_matches(&self, observed: &Self) -> Result<()> {
        observed.ensure_bounds()?;
        let mut alternates = observed.alternates.clone();
        alternates.sort_unstable();
        let mut endpoints = observed.endpoints.clone();
        endpoints.sort_unstable_by_key(|endpoint| (endpoint.address, endpoint.interface));
        ensure!(
            self.configuration == observed.configuration
                && self.alternates == alternates
                && self.endpoints == endpoints,
            "host cached USB layout differs from descriptors; reconnect required"
        );
        Ok(())
    }
}
