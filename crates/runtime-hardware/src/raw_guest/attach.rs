use crate::HardwareBroker;
use anyhow::{Context, Result, bail, ensure};
use firemage_guest_control_protocol::{
    Command, USB_PORT, USB_VERSION, UsbAttachmentState, UsbDataHello, UsbPrepare, UsbSpeed,
    UsbStatus, UsbToken,
};
use firemage_orm::vms::Model;
use firemage_wire::VmSpec;
use std::{io::Read, time::Duration};
use tokio::net::UnixStream;
use uuid::Uuid;

const HANDOFF_TIMEOUT: Duration = Duration::from_secs(8);

pub(crate) struct RawGuestAttachment {
    pub attachment: Uuid,
    pub generation: u64,
    pub devid: u32,
    pub speed: UsbSpeed,
}

impl HardwareBroker<'_> {
    /// Confirms guest attachment before the caller may take a physical host device.
    /// External cancellation closes its stream; unconsumed guest reservations expire without cleanup IO.
    pub(crate) async fn prepare_raw_guest(
        &self,
        row: &Model,
        spec: &VmSpec,
        attachment: RawGuestAttachment,
    ) -> Result<UnixStream> {
        let RawGuestAttachment {
            attachment,
            generation,
            devid,
            speed,
        } = attachment;
        firemage_errors::ensure_state!(
            matches!(row.state.as_str(), "running" | "ready"),
            "resume or start the VM before attaching raw USB"
        );
        firemage_errors::ensure_state!(
            self.host.is_managed_control_boot(row),
            "Raw USB requires the guest agent. Enable Guest agent in the VM configuration and restart; custom disks need a compatible helper and init."
        );
        let request = UsbPrepare {
            attachment,
            generation,
            devid,
            speed,
            token: token()?,
        };
        request.ensure_valid()?;
        let mut prepare_sent = false;
        let result = tokio::time::timeout(HANDOFF_TIMEOUT, async {
            let outer = self.host.guest_control_status(row, spec).await?.generation;
            let capability = self
                .raw_usb_command(row, spec, outer, Command::UsbCapabilities)
                .await?;
            ensure!(
                capability.available,
                "{}",
                capability.reason.as_deref().unwrap_or(
                    "guest VHCI is unavailable; select a compatible kernel and restart the VM"
                )
            );
            prepare_sent = true;
            let prepared = self
                .raw_usb_command(row, spec, outer, Command::UsbPrepare(request.clone()))
                .await?;
            ensure!(
                prepared
                    .attachments
                    .iter()
                    .any(|item| item.attachment == attachment
                        && item.generation == generation
                        && item.state == UsbAttachmentState::Prepared),
                "guest did not reserve the requested USB attachment"
            );
            let mut stream = self.host.connect_guest(row, spec, USB_PORT).await?;
            super::framing::handshake(
                &mut stream,
                &UsbDataHello {
                    version: USB_VERSION,
                    attachment,
                    generation,
                    token: request.token.clone(),
                },
            )
            .await?;
            loop {
                let status = self
                    .raw_usb_command(row, spec, outer, Command::UsbStatus)
                    .await?;
                if is_attached(&status, attachment, generation)? {
                    return Ok(stream);
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .context("guest USB attachment timed out")
        .and_then(|result| result);
        if result.is_err() && prepare_sent {
            // The failed/cancelled handoff future has dropped its stream before guest cleanup runs.
            let _ = self
                .detach_raw_guest(row, spec, attachment, generation)
                .await;
        }
        result
    }
}

fn token() -> Result<UsbToken> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(hex::encode(bytes).try_into()?)
}

pub(super) fn is_attached(status: &UsbStatus, attachment: Uuid, generation: u64) -> Result<bool> {
    status.ensure_valid()?;
    ensure!(status.available, "guest USB controller became unavailable");
    let item = status
        .attachments
        .iter()
        .find(|item| item.attachment == attachment)
        .context("guest lost the pending USB attachment")?;
    ensure!(
        item.generation == generation,
        "guest USB attachment generation changed"
    );
    match item.state {
        UsbAttachmentState::Prepared => Ok(false),
        UsbAttachmentState::Attached => Ok(true),
        UsbAttachmentState::Failed => bail!(
            "guest USB attachment failed: {}",
            item.error.as_deref().unwrap_or("unknown guest failure")
        ),
    }
}
