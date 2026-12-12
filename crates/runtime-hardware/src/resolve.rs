use crate::HardwareBroker;
use firemage_hardware_broker::{bluetooth::BluetoothObservation, usbmuxd::UsbmuxdObservation};
use firemage_wire::{HardwareGrant, HardwareIdentity, HardwareLifetime};

pub(super) struct Resolved {
    pub usbmuxd: Vec<(HardwareGrant, UsbmuxdObservation)>,
    pub bluetooth: Vec<(HardwareGrant, BluetoothObservation)>,
    pub unavailable: bool,
}
impl Resolved {
    pub fn observations(&self) -> Vec<uuid::Uuid> {
        let mut ids = self
            .usbmuxd
            .iter()
            .map(|(_, item)| item.id)
            .chain(self.bluetooth.iter().map(|(_, item)| item.id))
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }
}

impl HardwareBroker<'_> {
    pub(super) async fn resolve_hardware(
        &self,
        owner: &str,
        grants: &[HardwareGrant],
    ) -> anyhow::Result<Resolved> {
        let backends = self.hardware_backends().await?;
        let usbmuxd = backends
            .usbmuxd
            .as_ref()
            .map(|backend| {
                anyhow::Ok(
                    backend
                        .inventory
                        .read()
                        .map_err(|_| anyhow::anyhow!("usbmuxd inventory unavailable"))?
                        .devices(),
                )
            })
            .transpose()?
            .unwrap_or_default();
        let bluetooth = backends
            .bluetooth
            .as_ref()
            .map(|backend| backend.observations())
            .unwrap_or_default();
        let mut resolved = Resolved {
            usbmuxd: Vec::new(),
            bluetooth: Vec::new(),
            unavailable: false,
        };
        for grant in grants {
            let row = firemage_queries::hardware_device(
                self.host.db(),
                Some(owner),
                &grant.device.to_string(),
            )
            .await?;
            let identity: HardwareIdentity = serde_json::from_str(&row.identity)?;
            let lifetime: HardwareLifetime = serde_json::from_str(&row.lifetime)?;
            anyhow::ensure!(
                identity.method() == grant.access.method(),
                "hardware access profile differs from device"
            );
            match &identity {
                HardwareIdentity::RawUsb { .. } => {
                    anyhow::bail!("raw USB uses an independent device lease");
                }
                HardwareIdentity::Usbmuxd { udid } => {
                    if let Some(current) = usbmuxd.iter().find(|item| &item.udid == udid) {
                        resolved.usbmuxd.push((grant.clone(), current.clone()));
                    } else {
                        resolved.unavailable = true;
                    }
                }
                HardwareIdentity::Bluetooth { .. } => {
                    if let Some(current) = bluetooth.iter().find(|item| {
                        item.identity == identity
                            && item.lifetime == lifetime
                            && (lifetime == HardwareLifetime::Durable
                                || item.id.to_string() == row.observation)
                    }) {
                        resolved.bluetooth.push((grant.clone(), current.clone()));
                    } else {
                        resolved.unavailable = true;
                    }
                }
            }
        }
        Ok(resolved)
    }
}
