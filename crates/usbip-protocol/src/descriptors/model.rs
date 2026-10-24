use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferType {
    Control,
    Isochronous,
    Bulk,
    Interrupt,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EndpointDescriptor {
    pub address: u8,
    pub transfer_type: TransferType,
    pub max_packet_size: u16,
    pub interval: u8,
    /// The SuperSpeed companion's encoded MaxStreams value; zero means no streams.
    pub max_streams: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InterfaceDescriptor {
    pub configuration: u8,
    pub number: u8,
    pub alternate: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub endpoints: Vec<EndpointDescriptor>,
}

#[derive(Clone, Debug)]
pub struct DescriptorLayout {
    pub(super) device_class: u8,
    pub(super) configurations: BTreeMap<u8, Vec<InterfaceDescriptor>>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ActiveEndpoint {
    pub(crate) interface: Option<u8>,
    pub(crate) transfer_type: TransferType,
}

#[derive(Debug)]
pub(crate) struct ActiveLayout {
    pub(crate) configuration: u8,
    pub(crate) alternates: BTreeMap<u8, u8>,
    pub(super) endpoints: BTreeMap<u8, ActiveEndpoint>,
}

impl DescriptorLayout {
    pub fn device_class(&self) -> u8 {
        self.device_class
    }

    pub fn interfaces(&self) -> impl Iterator<Item = &InterfaceDescriptor> {
        self.configurations.values().flatten()
    }

    pub fn is_hub(&self) -> bool {
        self.device_class == 9 || self.interfaces().any(|interface| interface.class == 9)
    }

    pub fn is_bulk_streams_present(&self) -> bool {
        self.interfaces()
            .flat_map(|interface| &interface.endpoints)
            .any(|endpoint| endpoint.max_streams > 0)
    }

    pub(crate) fn activate(
        &self,
        configuration: u8,
        settings: &[(u8, u8)],
    ) -> Result<ActiveLayout> {
        ensure!(settings.len() <= 255, "too many USB alternate settings");
        let mut active = ActiveLayout {
            configuration,
            alternates: BTreeMap::new(),
            endpoints: BTreeMap::new(),
        };
        if configuration == 0 {
            ensure!(
                settings.is_empty(),
                "unconfigured device has alternate settings"
            );
            return Ok(active);
        }
        let interfaces = self
            .configurations
            .get(&configuration)
            .ok_or_else(|| anyhow::anyhow!("unknown USB configuration"))?;
        for interface in interfaces {
            active.alternates.entry(interface.number).or_insert(0);
        }
        let mut supplied = BTreeMap::new();
        for &(number, alternate) in settings {
            ensure!(
                supplied.insert(number, alternate).is_none(),
                "duplicate USB alternate setting"
            );
            ensure!(
                active.alternates.contains_key(&number),
                "unknown USB interface"
            );
            active.alternates.insert(number, alternate);
        }
        for (&number, &alternate) in &active.alternates {
            let interface = interfaces
                .iter()
                .find(|item| item.number == number && item.alternate == alternate)
                .ok_or_else(|| anyhow::anyhow!("unknown USB alternate setting"))?;
            for descriptor in &interface.endpoints {
                let endpoint = ActiveEndpoint {
                    interface: Some(number),
                    transfer_type: descriptor.transfer_type,
                };
                ensure!(
                    active
                        .endpoints
                        .insert(descriptor.address, endpoint)
                        .is_none(),
                    "overlapping active USB endpoints"
                );
                if descriptor.transfer_type == TransferType::Control {
                    ensure!(
                        active
                            .endpoints
                            .insert(descriptor.address | 0x80, endpoint)
                            .is_none(),
                        "overlapping control endpoint"
                    );
                }
            }
        }
        Ok(active)
    }
}

impl ActiveLayout {
    pub(crate) fn endpoint(&self, number: u8, direction: u32) -> Result<ActiveEndpoint> {
        if number == 0 {
            return Ok(ActiveEndpoint {
                interface: None,
                transfer_type: TransferType::Control,
            });
        }
        let address = number | if direction == 1 { 0x80 } else { 0 };
        self.endpoints
            .get(&address)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("USB endpoint is not active"))
    }
}
