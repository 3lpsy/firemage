use crate::HardwareBroker;
use anyhow::Result;
use firemage_errors::ExpectedContext;
use firemage_hardware_usbip::{ObservedDevice, UsbHost};
use firemage_wire::{
    HardwareCapability, HardwareIdentity, HardwareLifetime, HardwareMethod, HardwareObservation,
    HardwareState,
};
use std::sync::Arc;

impl HardwareBroker<'_> {
    pub(crate) fn is_raw_usb_enabled(&self) -> bool {
        self.host
            .config()
            .hardware
            .as_ref()
            .and_then(|config| config.raw_usb.as_ref())
            .is_some_and(|config| config.enabled)
    }

    pub(crate) async fn usb_host(&self) -> Result<Arc<UsbHost>> {
        self.hardware
            .raw
            .host
            .get_or_try_init(|| async { Ok(Arc::new(UsbHost::open()?)) })
            .await
            .cloned()
    }

    pub(crate) async fn raw_inventory(&self) -> Result<Vec<ObservedDevice>> {
        if !self.is_raw_usb_enabled() {
            return Ok(Vec::new());
        }
        let host = self.usb_host().await?;
        Ok(host.inventory()?.devices)
    }

    pub(crate) async fn raw_observations(&self) -> Result<Vec<HardwareObservation>> {
        Ok(self
            .raw_inventory()
            .await?
            .into_iter()
            .map(|device| HardwareObservation {
                id: device.observation,
                revision: 1,
                identity: identity(&device),
                name: if device.name.is_empty() {
                    format!("USB {:04x}:{:04x}", device.vendor, device.product)
                } else {
                    device.name
                },
                lifetime: if device.is_durable {
                    HardwareLifetime::Durable
                } else {
                    HardwareLifetime::Temporary
                },
            })
            .collect())
    }

    pub(crate) async fn raw_host_capability(&self) -> HardwareCapability {
        let (state, reason) = if !self.is_raw_usb_enabled() {
            (
                HardwareState::Disabled,
                Some(
                    "Enable raw USB in host configuration and restart the Firemage service.".into(),
                ),
            )
        } else {
            match self
                .usb_host()
                .await
                .and_then(|host| host.ensure_usbfs_available())
            {
                Ok(()) => (HardwareState::Present, None),
                Err(error) => (
                    HardwareState::Unavailable,
                    Some(format!(
                        "Host raw USB is unavailable: {}. Check USB device nodes, sysfs and cgroup v2 access.",
                        super::cleanup::diagnostic(&error)
                    )),
                ),
            }
        };
        HardwareCapability {
            method: HardwareMethod::RawUsb,
            state,
            reason,
            host: None,
        }
    }

    pub(crate) async fn resolve_raw_device(
        &self,
        owner: &str,
        device: uuid::Uuid,
        inventory: &[ObservedDevice],
    ) -> Result<ObservedDevice> {
        let row =
            firemage_queries::hardware_device(self.host.db(), Some(owner), &device.to_string())
                .await?;
        let identity: HardwareIdentity = serde_json::from_str(&row.identity)?;
        firemage_errors::ensure_valid!(
            identity.method() == HardwareMethod::RawUsb,
            "raw grant does not select a raw USB device"
        );
        let mut matches = inventory
            .iter()
            .filter(|current| is_device_match(&identity, current));
        let current = matches.next().expected(
            firemage_errors::Kind::Conflict,
            "Raw USB device is disconnected or its temporary observation expired.",
        )?;
        firemage_errors::ensure_state!(
            matches.next().is_none(),
            "Raw USB identity is ambiguous; enroll a current connection instead."
        );
        Ok(current.clone())
    }
}

fn identity(device: &ObservedDevice) -> HardwareIdentity {
    HardwareIdentity::RawUsb {
        vendor: device.vendor,
        product: device.product,
        serial: device.serial.clone(),
        descriptor_sha256: device.key.descriptor_sha256.clone(),
        observation: (!device.is_durable).then_some(device.observation),
    }
}

fn is_device_match(identity: &HardwareIdentity, device: &ObservedDevice) -> bool {
    let HardwareIdentity::RawUsb {
        vendor,
        product,
        serial,
        descriptor_sha256,
        observation,
    } = identity
    else {
        return false;
    };
    *vendor == device.vendor
        && *product == device.product
        && *serial == device.serial
        && *descriptor_sha256 == device.key.descriptor_sha256
        && observation.map_or(device.is_durable, |id| id == device.observation)
}

pub(crate) fn is_observation_match(
    identity: &HardwareIdentity,
    current: &HardwareObservation,
) -> bool {
    match (identity, &current.identity) {
        (
            HardwareIdentity::RawUsb {
                vendor,
                product,
                serial,
                descriptor_sha256,
                observation: Some(id),
            },
            HardwareIdentity::RawUsb {
                vendor: cv,
                product: cp,
                serial: cs,
                descriptor_sha256: cd,
                ..
            },
        ) => {
            vendor == cv
                && product == cp
                && serial == cs
                && descriptor_sha256 == cd
                && *id == current.id
        }
        _ => *identity == current.identity,
    }
}
