use crate::HardwareBroker;
use anyhow::{Context, Result, ensure};
use firemage_guest_control_protocol::{Command, Request, UsbStatus, VERSION};
use firemage_orm::vms::Model;
use firemage_wire::VmSpec;
use std::time::Duration;
use uuid::Uuid;

pub(super) const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);

impl HardwareBroker<'_> {
    pub(super) async fn raw_usb_command(
        &self,
        row: &Model,
        spec: &VmSpec,
        outer_generation: u64,
        command: Command,
    ) -> Result<UsbStatus> {
        ensure!(command.is_usb(), "expected USB guest command");
        self.host
            .guest_control_response(
                row,
                spec,
                &Request {
                    version: VERSION,
                    request_id: Uuid::new_v4().to_string(),
                    expected_generation: outer_generation,
                    generation: outer_generation,
                    command,
                },
            )
            .await?
            .usb
            .context("guest omitted USB capability")
    }

    /// Physical revocation must close the host stream before this best-effort guest cleanup.
    pub(crate) async fn detach_raw_guest(
        &self,
        row: &Model,
        spec: &VmSpec,
        attachment: Uuid,
        generation: u64,
    ) -> Result<()> {
        tokio::time::timeout(CLEANUP_TIMEOUT, async {
            let current = self.host.guest_control_status(row, spec).await?;
            self.raw_usb_command(
                row,
                spec,
                current.generation,
                Command::UsbDetach {
                    attachment,
                    generation,
                },
            )
            .await?;
            anyhow::Ok(())
        })
        .await
        .context("guest USB cleanup timed out")?
    }
}
