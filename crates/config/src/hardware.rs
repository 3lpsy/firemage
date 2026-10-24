use anyhow::{Result, ensure};
use firemage_unix_tunnel::{HostEndpoint, ReservedPeers};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareHost {
    pub uid: u32,
    pub gid: u32,
    /// Whole-device attachment; `usbip` is the older table name.
    #[serde(alias = "usbip")]
    pub raw_usb: Option<HardwareRawUsb>,
    /// Host usbmuxd forwarding; `usb` is the older table name.
    #[serde(alias = "usb")]
    pub usbmuxd: Option<HardwareUsbmuxd>,
    pub bluetooth: Option<HardwareBluetooth>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareRawUsb {
    pub enabled: bool,
}

/// An omitted `peer_uid` is discovered from the socket owner; a set one locks it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareUsbmuxd {
    #[serde(default = "usbmuxd_socket")]
    pub socket: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_uid: Option<u32>,
}

/// Omitted `adapters` means every BlueZ adapter, re-read on each inventory refresh.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareBluetooth {
    #[serde(default = "bus_socket")]
    pub socket: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_uid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapters: Option<Vec<String>>,
}

fn usbmuxd_socket() -> PathBuf {
    "/run/usbmuxd".into()
}
fn bus_socket() -> PathBuf {
    "/run/dbus/system_bus_socket".into()
}

impl HardwareHost {
    pub fn ensure_valid(&self) -> Result<()> {
        ensure!(
            self.uid > 0 && self.uid < u32::MAX && self.gid > 0 && self.gid < u32::MAX,
            "set [server.hardware] uid and gid to a dedicated non-root account"
        );
        let reserved = ReservedPeers::default();
        for endpoint in [
            self.usbmuxd_endpoint(&reserved),
            self.bluetooth_endpoint(&reserved),
        ]
        .into_iter()
        .flatten()
        {
            endpoint.ensure_valid()?;
        }
        if let Some(adapters) = self
            .bluetooth
            .as_ref()
            .and_then(|bluetooth| bluetooth.adapters.as_ref())
        {
            ensure!(
                !adapters.is_empty(),
                "omit adapters to use every BlueZ adapter"
            );
            ensure!(
                adapters.len() <= 16,
                "Bluetooth accepts at most 16 host adapter identities"
            );
            let mut seen = BTreeSet::new();
            for adapter in adapters {
                firemage_hardware_types::ensure_bluetooth_address(adapter)?;
                ensure!(seen.insert(adapter), "duplicate Bluetooth adapter");
            }
        }
        Ok(())
    }

    /// `reserved` comes from `Server::reserved_peers` so discovery refuses Firemage's own identities.
    pub fn usbmuxd_endpoint(&self, reserved: &ReservedPeers) -> Option<HostEndpoint> {
        self.usbmuxd
            .as_ref()
            .map(|usbmuxd| self.endpoint(usbmuxd.socket.clone(), usbmuxd.peer_uid, reserved))
    }

    pub fn bluetooth_endpoint(&self, reserved: &ReservedPeers) -> Option<HostEndpoint> {
        self.bluetooth
            .as_ref()
            .map(|bluetooth| self.endpoint(bluetooth.socket.clone(), bluetooth.peer_uid, reserved))
    }

    fn endpoint(
        &self,
        path: PathBuf,
        peer_uid: Option<u32>,
        reserved: &ReservedPeers,
    ) -> HostEndpoint {
        HostEndpoint {
            path,
            uid: self.uid,
            gid: self.gid,
            peer_uid,
            reserved: reserved.clone(),
        }
    }
}

pub(crate) fn parse(value: &str) -> Result<HardwareHost, String> {
    let config: HardwareHost = serde_json::from_str(value)
        .map_err(|_| "hardware requires a JSON host configuration".to_owned())?;
    config.ensure_valid().map_err(|error| error.to_string())?;
    Ok(config)
}
