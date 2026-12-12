use crate::Runtime;
use firemage_guest_control_protocol::{Command, Status};
use firemage_wire::VmSpec;

impl Runtime {
    pub(crate) async fn change_guest_control(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        command: Command,
    ) -> anyhow::Result<Status> {
        let thaw = matches!(command, Command::Thaw);
        let exchange = async {
            if matches!(command, Command::Freeze) && self.guest_mount_run_identity(row)?.is_some() {
                return self.mounts_suspend_owned(row, spec).await;
            }
            if thaw && self.guest_mount_run_identity(row)?.is_some() {
                return self.mounts_resume_owned(row, spec).await;
            }
            if matches!(command, Command::ReplaceMounts { .. }) {
                firemage_errors::ensure_state!(
                    self.guest_mount_run_identity(row)?.is_some(),
                    "live mounts require a fresh compatible guest boot"
                );
            }
            let status = self.guest_control_status(row, spec).await?;
            let changes = matches!(
                command,
                Command::ReplaceMounts { .. }
                    | Command::RenewMount { .. }
                    | Command::Terminal { .. }
            );
            let generation = if changes {
                status
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("guest generation exhausted"))?
            } else {
                status.generation
            };
            self.guest_control(
                row,
                spec,
                &firemage_guest_control_protocol::Request {
                    version: if command.is_mount_v2() {
                        firemage_guest_control_protocol::MOUNT_CONTROL_VERSION
                    } else {
                        firemage_guest_control_protocol::VERSION
                    },
                    request_id: uuid::Uuid::new_v4().to_string(),
                    expected_generation: status.generation,
                    generation,
                    command,
                },
            )
            .await
        };
        if thaw {
            return tokio::time::timeout(std::time::Duration::from_secs(3), exchange)
                .await
                .map_err(|_| firemage_errors::upstream!("guest thaw timed out"))?;
        }
        let token = self.live_update_token(&row.id);
        tokio::select! {
            result = tokio::time::timeout_at(self.live_mount_deadline(&row.id), exchange) => result.map_err(|_| firemage_errors::upstream!("mount update phase timed out"))?,
            _ = token.cancelled() => anyhow::bail!("live update cancelled"),
        }
    }

    pub(crate) async fn thaw_live_workload(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let thaw = self.change_guest_control(row, spec, Command::Thaw);
        super::logged::logged(&row.id, "thaw", thaw).await?;
        Ok(())
    }

    pub(crate) async fn abort_live_workload(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if self.guest_mount_run_identity(row)?.is_some() {
            super::logged::logged(&row.id, "abort", self.mounts_abort_owned(row, spec)).await
        } else {
            self.thaw_live_workload(row, spec).await
        }
    }
}
