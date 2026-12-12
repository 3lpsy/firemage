use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};

use super::{DescriptorLayout, InterfaceDescriptor};
use crate::MAX_DESCRIPTOR_BYTES;

impl DescriptorLayout {
    /// Parse the complete host-observed sysfs descriptor blob, never descriptors supplied by a guest.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(
            (18..=MAX_DESCRIPTOR_BYTES).contains(&bytes.len()),
            "invalid USB descriptor blob size"
        );
        ensure!(
            bytes[0] == 18 && bytes[1] == 1,
            "missing USB device descriptor"
        );
        ensure!(bytes[17] > 0, "USB device has no configurations");
        let mut result = Self {
            device_class: bytes[4],
            configurations: BTreeMap::new(),
        };
        let mut cursor = 18;
        while cursor < bytes.len() {
            ensure!(bytes.len() - cursor >= 9, "truncated USB configuration");
            let header = &bytes[cursor..cursor + 9];
            ensure!(
                header[0] == 9 && header[1] == 2 && header[5] != 0,
                "invalid USB configuration descriptor"
            );
            let length = u16::from_le_bytes([header[2], header[3]]) as usize;
            ensure!(
                length >= 9 && length <= bytes.len() - cursor,
                "invalid USB configuration total length"
            );
            let interfaces =
                parse_configuration(&bytes[cursor..cursor + length], header[5], header[4])?;
            ensure!(
                result
                    .configurations
                    .insert(header[5], interfaces)
                    .is_none(),
                "duplicate USB configuration"
            );
            cursor += length;
        }
        ensure!(
            result.configurations.len() == bytes[17] as usize,
            "USB configuration count mismatch"
        );
        // Validate each default layout now; other alternate combinations are checked before activation.
        for &configuration in result.configurations.keys() {
            result.activate(configuration, &[])?;
        }
        Ok(result)
    }
}

fn parse_configuration(
    bytes: &[u8],
    configuration: u8,
    expected_interfaces: u8,
) -> Result<Vec<InterfaceDescriptor>> {
    let mut result = Vec::new();
    let mut current: Option<InterfaceDescriptor> = None;
    let mut expected_endpoints = 0;
    let mut last_endpoint = None;
    let mut cursor = 9;
    while cursor < bytes.len() {
        ensure!(bytes.len() - cursor >= 2, "truncated USB descriptor");
        let length = bytes[cursor] as usize;
        ensure!(
            length >= 2 && length <= bytes.len() - cursor,
            "invalid USB descriptor length"
        );
        let descriptor = &bytes[cursor..cursor + length];
        match descriptor[1] {
            4 => {
                finish_interface(&mut result, current.take(), expected_endpoints)?;
                ensure!(length == 9, "invalid USB interface descriptor");
                expected_endpoints = descriptor[4] as usize;
                ensure!(expected_endpoints <= 30, "too many USB interface endpoints");
                current = Some(InterfaceDescriptor {
                    configuration,
                    number: descriptor[2],
                    alternate: descriptor[3],
                    class: descriptor[5],
                    subclass: descriptor[6],
                    protocol: descriptor[7],
                    endpoints: Vec::new(),
                });
                last_endpoint = None;
            }
            5 => {
                let interface = current
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("USB endpoint precedes interface"))?;
                let endpoint = super::endpoint::parse(descriptor)?;
                ensure!(
                    !interface
                        .endpoints
                        .iter()
                        .any(|item| item.address == endpoint.address),
                    "duplicate USB endpoint"
                );
                ensure!(
                    interface.endpoints.len() < expected_endpoints,
                    "too many USB endpoint descriptors"
                );
                interface.endpoints.push(endpoint);
                last_endpoint = Some(false);
            }
            0x30 => {
                ensure!(
                    last_endpoint == Some(false),
                    "USB SuperSpeed companion is misplaced"
                );
                let endpoint = current
                    .as_mut()
                    .and_then(|interface| interface.endpoints.last_mut())
                    .ok_or_else(|| anyhow::anyhow!("USB companion lacks endpoint"))?;
                super::endpoint::companion(endpoint, descriptor)?;
                last_endpoint = Some(true);
            }
            0x31 => {
                ensure!(
                    last_endpoint == Some(true) && length == 8,
                    "invalid SuperSpeedPlus companion"
                );
                let endpoint = current
                    .as_ref()
                    .and_then(|interface| interface.endpoints.last())
                    .ok_or_else(|| anyhow::anyhow!("USB companion lacks endpoint"))?;
                ensure!(
                    endpoint.transfer_type == super::TransferType::Isochronous,
                    "non-ISO SuperSpeedPlus companion"
                );
                last_endpoint = None;
            }
            1 | 2 | 3 | 6 | 7 | 15 => {
                anyhow::bail!("unexpected structural USB descriptor in configuration")
            }
            _ => {
                last_endpoint = None;
            }
        }
        cursor += length;
    }
    finish_interface(&mut result, current, expected_endpoints)?;
    let numbers: BTreeSet<u8> = result.iter().map(|interface| interface.number).collect();
    ensure!(
        numbers.len() == expected_interfaces as usize,
        "USB interface count mismatch"
    );
    for number in numbers {
        ensure!(
            result
                .iter()
                .any(|item| item.number == number && item.alternate == 0),
            "USB interface lacks alternate zero"
        );
    }
    Ok(result)
}

fn finish_interface(
    result: &mut Vec<InterfaceDescriptor>,
    current: Option<InterfaceDescriptor>,
    expected: usize,
) -> Result<()> {
    if let Some(interface) = current {
        ensure!(
            interface.endpoints.len() == expected,
            "USB endpoint count mismatch"
        );
        ensure!(
            !result.iter().any(
                |item| item.number == interface.number && item.alternate == interface.alternate
            ),
            "duplicate USB interface alternate"
        );
        result.push(interface);
    }
    Ok(())
}
