use crate::Runtime;
use anyhow::Context;
use firemage_guest_control_protocol::{Command, Request, Response, Status, VERSION};
use firemage_wire::VmSpec;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

impl Runtime {
    pub(crate) async fn guest_control_status(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<Status> {
        self.guest_control(
            row,
            spec,
            &Request {
                version: VERSION,
                request_id: uuid::Uuid::new_v4().to_string(),
                expected_generation: 0,
                generation: 0,
                command: Command::Status,
            },
        )
        .await
    }
    pub(crate) async fn guest_control(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        request: &Request,
    ) -> anyhow::Result<Status> {
        Ok(self
            .guest_control_response(row, spec, request)
            .await?
            .status)
    }

    pub(crate) async fn guest_control_response(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        request: &Request,
    ) -> anyhow::Result<Response> {
        anyhow::ensure!(
            self.is_managed_control_boot(row),
            "this boot has no managed guest control; start a compatible managed guest"
        );
        request.ensure_valid()?;
        let bytes = firemage_guest_control_protocol::encode(request)?;
        let started = std::time::Instant::now();
        let response = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            let mut stream = self
                .connect_guest(row, spec, firemage_guest_control_protocol::PORT)
                .await?;
            stream.write_u32(bytes.len() as u32).await?;
            stream.write_all(&bytes).await?;
            let length = stream.read_u32().await? as usize;
            if length > firemage_guest_control_protocol::MAX_FRAME_BYTES {
                return Err(super::InvalidControlReply::new(anyhow::anyhow!(
                    "guest control response exceeds limit"
                ))
                .into());
            }
            let mut bytes = vec![0; length];
            stream.read_exact(&mut bytes).await?;
            let response: Response = firemage_guest_control_protocol::decode(&bytes)
                .map_err(|error| super::InvalidControlReply::new(error.into()))?;
            super::response::ensure_valid(request, &response)
                .map_err(super::InvalidControlReply::new)?;
            anyhow::Ok(response)
        })
        .await
        .context("guest control timed out")
        .and_then(|result| result);
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match &response {
            Ok(_) => {
                tracing::debug!(vm = %row.id, request = %request.request_id, elapsed_ms, "guest control request")
            }
            Err(error) => {
                tracing::debug!(vm = %row.id, request = %request.request_id, elapsed_ms, error = %format_args!("{error:#}"), "guest control failed")
            }
        }
        let response = response?;
        if matches!(
            request.command,
            Command::ReplaceMounts { .. } | Command::RenewMount { .. } | Command::Terminal { .. }
        ) {
            self.record_guest_control_status(row, &response.status)?;
        }
        Ok(response)
    }
}
