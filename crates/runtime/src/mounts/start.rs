use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_mount_types::MountStartup;
use firemage_trace_context::{Operation, Unit};
use firemage_wire::VmSpec;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum StartMode {
    Initial,
    Restore,
    Reconnect,
    Recovery,
}

impl StartMode {
    fn phase(self) -> &'static str {
        match self {
            Self::Initial => "start",
            Self::Restore => "restore",
            Self::Reconnect => "reconnect",
            Self::Recovery => "recovery",
        }
    }
}

struct Starting {
    tokens: super::supervisor::StartTokens,
    id: String,
}
impl Drop for Starting {
    fn drop(&mut self) {
        self.tokens.lock_for_cleanup().remove(&self.id);
    }
}

impl Runtime {
    pub(crate) async fn mounts_start(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        mode: StartMode,
    ) -> anyhow::Result<()> {
        if mode == StartMode::Reconnect {
            return self.queue_vm_mount_recovery(row, spec).await;
        }
        let start = Box::pin(self.mounts_start_once(row, spec, mode));
        if spec.mounts.is_empty() {
            return start
                .instrument(firemage_vm_log_layer::vm_span!(row.id, Mount))
                .await;
        }
        let unit = Unit::new(Operation::MountSync)
            .with_vm(&row.id)
            .with_items(spec.mounts.len());
        unit.run_result(super::logged::logged(&row.id, mode.phase(), start))
            .await
    }

    async fn mounts_start_once(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        mode: StartMode,
    ) -> anyhow::Result<()> {
        let token = CancellationToken::new();
        {
            let mut tokens = self.mount_start_tokens.lock_checked("mount start tokens")?;
            self.ensure_live_update_active(&row.id)?;
            firemage_errors::ensure_state!(
                !tokens.contains_key(&row.id),
                "mount start already in progress"
            );
            tokens.insert(row.id.clone(), token.clone());
        }
        let _starting = Starting {
            tokens: self.mount_start_tokens.clone(),
            id: row.id.clone(),
        };
        let result = tokio::select! {
            _ = token.cancelled() => Err(anyhow::anyhow!("mount start cancelled")),
            result = async {
                if mode == StartMode::Initial { self.mounts_start_inner(row,spec,mode).await }
                else { tokio::time::timeout(Duration::from_secs(60),self.mounts_start_inner(row,spec,mode)).await.map_err(anyhow::Error::from)? }
            } => result,
        };
        if result.is_err() {
            self.stop_mount_supervisor(&row.id).await?;
        }
        result
    }

    async fn mounts_start_inner(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        mode: StartMode,
    ) -> anyhow::Result<()> {
        let current = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
        let Some(run) = self.mounts_prepare_run(&current, spec, mode).await? else {
            return Ok(());
        };
        let supervisor = self
            .ensure_mount_supervisor(&current, spec, &run, false)
            .await?;
        let mut required = run.current_bindings.clone();
        if mode == StartMode::Initial {
            required.retain(|binding| {
                run.boot_bindings.iter().any(|boot| {
                    boot.mount_id == binding.config.attachment.mount_id
                        && boot.generation == binding.generation
                        && boot.startup == MountStartup::Blocking
                })
            });
        }
        let deadline = tokio::time::Instant::now()
            + Duration::from_secs(if mode == StartMode::Initial { 300 } else { 60 });
        let requests = self
            .enqueue_mount_bindings(
                &supervisor,
                &current,
                spec,
                &required,
                super::supervisor::PassOptions {
                    restore: mode != StartMode::Initial,
                    deadline: Some(deadline),
                    ..Default::default()
                },
            )
            .await?;
        self.await_mount_bindings(&supervisor, &requests, deadline)
            .await?;
        if mode == StartMode::Initial {
            self.mounts_release_boot(&current, spec, &run).await?;
        } else {
            self.mounts_resume_owned(&current, spec).await?;
            self.clear_mounts_frozen(&current.id)?;
        }
        let background = run
            .current_bindings
            .iter()
            .filter(|binding| !required.contains(binding))
            .cloned()
            .collect::<Vec<_>>();
        self.enqueue_mount_bindings(
            &supervisor,
            &current,
            spec,
            &background,
            super::supervisor::PassOptions::default(),
        )
        .await?;
        Ok(())
    }
}
