use crate::Runtime;
use firemage_guest_control_protocol::{
    Command, MAX_FRAME_BYTES, MOUNT_CONTROL_VERSION, Request, Response,
};
use firemage_mount_types::VmMountStatus;
use firemage_wire::VmSpec;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

impl Runtime {
    // Status has its own absolute deadline and never acquires VM or worker control gates.
    pub(crate) async fn guest_mount_progress(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<VmMountStatus> {
        tokio::time::timeout(Duration::from_secs(2), async {
            let request = Request {
                version: MOUNT_CONTROL_VERSION,
                request_id: uuid::Uuid::new_v4().to_string(),
                expected_generation: 0,
                generation: 0,
                command: Command::MountStatus,
            };
            request.ensure_valid()?;
            let bytes = firemage_guest_control_protocol::encode(&request)?;
            let mut stream = self
                .connect_guest(row, spec, firemage_guest_control_protocol::PORT)
                .await?;
            stream.write_u32(bytes.len() as u32).await?;
            stream.write_all(&bytes).await?;
            read_progress(&request, &mut stream).await
        })
        .await
        .map_err(|_| firemage_errors::upstream!("guest mount status timed out"))?
        // Every failure past the request is the guest's: unreachable, slow or out of protocol.
        .map_err(|error| firemage_errors::mark(firemage_errors::Kind::Upstream, error))
    }
}

pub(super) async fn read_progress(
    request: &Request,
    stream: &mut tokio::net::UnixStream,
) -> anyhow::Result<VmMountStatus> {
    let length = stream.read_u32().await? as usize;
    anyhow::ensure!(
        length > 0 && length <= MAX_FRAME_BYTES,
        "invalid mount status frame"
    );
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    let response: Response = firemage_guest_control_protocol::decode(&bytes)?;
    anyhow::ensure!(
        response.version == MOUNT_CONTROL_VERSION
            && response.request_id == request.request_id
            && response.error.is_none()
            && response.usb.is_none()
            && response.mount_capabilities.is_none(),
        "invalid mount status response identity"
    );
    let progress = response
        .mount_progress
        .ok_or_else(|| anyhow::anyhow!("guest mount progress unavailable"))?;
    progress.ensure_valid().map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        serde_json::to_vec(&progress)?.len() <= firemage_mount_types::MAX_PUBLIC_MOUNT_STATUS_BYTES,
        "guest mount progress exceeds limit"
    );
    Ok(progress)
}
