use crate::{HardwareMethod, MAX_VM_DEVICES};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareAccess {
    RawUsb,
    #[serde(alias = "ios-device")]
    Usbmuxd,
    Observe,
    Device,
}

impl HardwareAccess {
    pub fn method(self) -> HardwareMethod {
        match self {
            Self::RawUsb => HardwareMethod::RawUsb,
            Self::Usbmuxd => HardwareMethod::Usbmuxd,
            Self::Observe | Self::Device => HardwareMethod::Bluetooth,
        }
    }

    pub fn is_network_service(self) -> bool {
        self.method().is_network_service()
    }

    pub fn is_no_broader_than(self, previous: Self) -> bool {
        self == previous || (self == Self::Observe && previous == Self::Device)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareGrant {
    pub id: uuid::Uuid,
    pub device: uuid::Uuid,
    pub access: HardwareAccess,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareGrants {
    #[serde(default)]
    pub grants: Vec<HardwareGrant>,
    #[serde(default)]
    pub recording: bool,
}

impl HardwareGrants {
    pub fn ensure_valid(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            self.grants.len() <= MAX_VM_DEVICES,
            "at most 16 hardware devices per VM"
        );
        let mut bindings = BTreeSet::new();
        let mut devices = BTreeSet::new();
        for grant in &self.grants {
            firemage_errors::ensure_valid!(
                !grant.id.is_nil()
                    && !grant.device.is_nil()
                    && bindings.insert(grant.id)
                    && devices.insert(grant.device),
                "invalid or duplicate hardware grant"
            );
        }
        Ok(())
    }

    /// Owners may remove or narrow existing bindings, but cannot introduce new authority.
    pub fn ensure_withdrawal_from(&self, previous: &Self) -> Result<()> {
        self.ensure_valid()?;
        firemage_errors::ensure_valid!(
            self.grants
                .iter()
                .all(|grant| previous.grants.iter().any(|old| {
                    grant.id == old.id
                        && grant.device == old.device
                        && grant.access.is_no_broader_than(old.access)
                })),
            "administrator authority is required to grant hardware"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareUpdate {
    pub revision: u64,
    pub desired: HardwareGrants,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareEndpoints {
    /// Older servers named this `usb`; the input alias keeps their status readable.
    #[serde(alias = "usb")]
    pub usbmuxd: Option<u16>,
    pub bluetooth: Option<u16>,
}

impl HardwareEndpoints {
    pub fn port(&self, method: HardwareMethod) -> Option<u16> {
        match method {
            HardwareMethod::RawUsb => None,
            HardwareMethod::Usbmuxd => self.usbmuxd,
            HardwareMethod::Bluetooth => self.bluetooth,
        }
    }

    /// Reservation slot for a service method; raw USB has none.
    pub fn port_mut(&mut self, method: HardwareMethod) -> Option<&mut Option<u16>> {
        match method {
            HardwareMethod::RawUsb => None,
            HardwareMethod::Usbmuxd => Some(&mut self.usbmuxd),
            HardwareMethod::Bluetooth => Some(&mut self.bluetooth),
        }
    }

    pub fn ports(&self) -> impl Iterator<Item = u16> {
        [self.usbmuxd, self.bluetooth].into_iter().flatten()
    }

    /// Reserved ports never move; a new document may only add reservations.
    pub fn ensure_retains(&self, reserved: &Self) -> Result<()> {
        firemage_errors::ensure_valid!(
            HardwareMethod::network_services().all(|method| reserved
                .port(method)
                .is_none_or(|port| self.port(method) == Some(port))),
            "hardware endpoint reservations cannot move"
        );
        Ok(())
    }

    pub fn ensure_valid(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            self.ports().all(|p| p >= 1024),
            "invalid hardware endpoint reservation"
        );
        firemage_errors::ensure_valid!(
            self.usbmuxd.is_none() || self.usbmuxd != self.bluetooth,
            "duplicate hardware endpoint reservation"
        );
        Ok(())
    }

    /// Guest variables of every reserved method, granted or not.
    pub fn environment(&self) -> BTreeMap<String, String> {
        self.variables()
            .map(|(_, name, value)| (name.into(), value))
            .collect()
    }

    /// Guest variables of reserved methods: the value while `grants` holds a grant for the
    /// method, `None` once it does not (the guest unsets the name).
    pub fn granted_environment(&self, grants: &HardwareGrants) -> BTreeMap<String, Option<String>> {
        self.variables()
            .map(|(method, name, value)| {
                let granted = grants
                    .grants
                    .iter()
                    .any(|grant| grant.access.method() == method);
                (name.into(), granted.then_some(value))
            })
            .collect()
    }

    fn variables(&self) -> impl Iterator<Item = (HardwareMethod, &'static str, String)> {
        let usbmuxd = self.usbmuxd.map(|port| {
            (
                HardwareMethod::Usbmuxd,
                "USBMUXD_SOCKET_ADDRESS",
                format!("tcp://gateway.firemage.internal:{port}"),
            )
        });
        let bluetooth = self.bluetooth.map(|port| {
            (
                HardwareMethod::Bluetooth,
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("tcp:host=gateway.firemage.internal,port={port}"),
            )
        });
        [usbmuxd, bluetooth].into_iter().flatten()
    }
}
