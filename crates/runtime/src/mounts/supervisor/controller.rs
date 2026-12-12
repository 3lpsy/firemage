use super::{
    driver,
    state::{Outcome, PassOptions, Supervisor, Work},
};
use crate::state_lock::StateLock;
use crate::{Runtime, guest_control::MountRunIdentity};
use firemage_guest_control_protocol::Binding;
use firemage_mount_types::MountErrorCode;
use firemage_orm::vms;
use firemage_wire::VmSpec;
use std::{collections::BTreeMap, sync::Arc};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

impl Runtime {
    pub(crate) async fn ensure_mount_supervisor(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        run: &MountRunIdentity,
        allow_stopping: bool,
    ) -> anyhow::Result<Arc<Supervisor>> {
        if let Some(current) = self
            .mount_supervisors
            .lock_checked("mount supervisors")?
            .get(&row.id)
            .cloned()
        {
            anyhow::ensure!(
                current.run.run_token == run.run_token
                    && current.run.pid == run.pid
                    && current.run.process_start == run.process_start
                    && !current.cancelled.is_cancelled(),
                "mount supervisor belongs to a different run"
            );
            return Ok(current);
        }
        if !allow_stopping {
            self.ensure_live_update_active(&row.id)?;
        }
        let (commands, input) = mpsc::channel(32);
        let (states, results) = watch::channel(BTreeMap::new());
        let supervisor = Arc::new(Supervisor {
            run: run.clone(),
            cancelled: CancellationToken::new(),
            commands,
            states: results,
            task: tokio::sync::Mutex::new(None),
            bindings: Default::default(),
            admitted: Default::default(),
        });
        for binding in &run.current_bindings {
            supervisor
                .bindings
                .lock_checked("mount binding admissions")?
                .insert(
                    binding.config.attachment.mount_id.clone(),
                    supervisor.cancelled.child_token(),
                );
        }
        // Registry insertion precedes spawning, so Stop can cancel every admitted controller.
        {
            let mut supervisors = self.mount_supervisors.lock_checked("mount supervisors")?;
            if !allow_stopping {
                self.ensure_live_update_active(&row.id)?;
            }
            anyhow::ensure!(
                !supervisors.contains_key(&row.id),
                "mount supervisor already exists"
            );
            supervisors.insert(row.id.clone(), supervisor.clone());
        }
        let span = firemage_vm_log_layer::vm_span!(row.id, Mount);
        tracing::debug!(parent: &span, bindings = run.current_bindings.len(), "mount supervisor started");
        let task = tokio::spawn(
            driver::run(
                self.clone(),
                row.clone(),
                spec.clone(),
                supervisor.cancelled.clone(),
                input,
                states,
            )
            .instrument(span),
        );
        *supervisor.task.lock().await = Some(task);
        Ok(supervisor)
    }

    pub(crate) async fn enqueue_mount_bindings(
        &self,
        supervisor: &Arc<Supervisor>,
        row: &vms::Model,
        spec: &VmSpec,
        bindings: &[Binding],
        options: PassOptions,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let run = self
            .guest_mount_run_identity(row)?
            .ok_or_else(|| anyhow::anyhow!("mount run disappeared"))?;
        let mut tokens = supervisor
            .bindings
            .lock_checked("mount binding admissions")?;
        for binding in bindings {
            anyhow::ensure!(
                run.current_bindings.contains(binding),
                "mount controller binding changed; replace the controller before admission"
            );
            self.ensure_mount_access_current(&row.owner_id, &binding.config.attachment.mount_id)?;
        }
        // The controller retries admitted Background work itself; Refresh adds only new bindings.
        let mut admitted = supervisor
            .admitted
            .lock_checked("mount admitted bindings")?;
        let work = bindings
            .iter()
            .filter(|binding| {
                options.deadline.is_some()
                    || !admitted.contains(&binding.config.attachment.mount_id)
            })
            .map(|binding| Work {
                row: row.clone(),
                spec: spec.clone(),
                run: run.clone(),
                binding: binding.clone(),
                restore: options.restore,
                reset_baseline: spec.kind().is_job()
                    && run.phase == firemage_mount_types::MountRunPhase::Preparing,
                blocking: options.deadline.is_some(),
                deadline: options.deadline,
                allow_stopping: options.allow_stopping,
                request: uuid::Uuid::new_v4().to_string(),
                cancelled: tokens
                    .entry(binding.config.attachment.mount_id.clone())
                    .or_insert_with(|| supervisor.cancelled.child_token())
                    .child_token(),
            })
            .collect::<Vec<_>>();
        drop(tokens);
        if work.is_empty() {
            return Ok(BTreeMap::new());
        }
        let ids = work
            .iter()
            .map(|work| work.id().to_owned())
            .collect::<Vec<_>>();
        let requests = work
            .iter()
            .map(|work| (work.id().to_owned(), work.request.clone()))
            .collect();
        supervisor
            .commands
            .try_send(work)
            .map_err(|error| anyhow::anyhow!("mount admission queue unavailable: {error}"))?;
        admitted.extend(ids);
        Ok(requests)
    }

    pub(crate) async fn await_mount_bindings(
        &self,
        supervisor: &Arc<Supervisor>,
        requests: &BTreeMap<String, String>,
        deadline: Instant,
    ) -> anyhow::Result<()> {
        let mut states = supervisor.states.clone();
        loop {
            let outcomes = states.borrow().clone();
            if requests.iter().all(|(id, request)| {
                outcomes.get(id) == Some(&(request.clone(), Outcome::Committed))
            }) {
                return Ok(());
            }
            if let Some((id, code)) = requests.iter().find_map(|(id, request)| {
                match outcomes
                    .get(id)
                    .filter(|(current, _)| current == request)
                    .map(|(_, outcome)| outcome)
                {
                    Some(Outcome::Failed(
                        code @ (MountErrorCode::BindingUnavailable
                        | MountErrorCode::Removed
                        | MountErrorCode::RestartRequired),
                    )) => Some((id, *code)),
                    _ => None,
                }
            }) {
                return Err(self.mount_wait_error(id, code.message()).await);
            }
            tokio::select! {
                _ = supervisor.cancelled.cancelled() => anyhow::bail!("mount synchronization cancelled"),
                result = tokio::time::timeout_at(deadline, states.changed()) => {
                    match result {
                        Ok(changed) => changed?,
                        Err(_) => {
                            let id = requests.iter().find(|(id, request)| outcomes.get(*id) != Some(&((*request).clone(), Outcome::Committed))).map(|(id,_)| id.as_str()).unwrap_or("unknown");
                            return Err(self.mount_wait_error(id, "Synchronization did not finish before the deadline.").await);
                        }
                    }
                }
            }
        }
    }

    async fn mount_wait_error(&self, id: &str, message: &str) -> anyhow::Error {
        let name = firemage_queries::mounts_all(&self.db)
            .await
            .ok()
            .and_then(|rows| rows.into_iter().find(|row| row.id == id))
            .map(|row| row.name)
            .unwrap_or_else(|| id.to_owned());
        let detail = match self.mount_worker_client(id).await {
            Ok(client) => crate::spawn_blocking_operation(move || client.status())
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|status| status.error),
            Err(_) => None,
        };
        match detail {
            Some(detail) => anyhow::anyhow!("Mount {name}: {message} {detail}"),
            None => anyhow::anyhow!("Mount {name}: {message}"),
        }
    }

    pub(crate) async fn queue_vm_mount_recovery(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let Some(run) = self.guest_mount_run_identity(row)? else {
            firemage_errors::ensure_state!(
                spec.mounts.is_empty(),
                "legacy mounted guests require a fresh compatible boot"
            );
            return Ok(());
        };
        let supervisor = self.ensure_mount_supervisor(row, spec, &run, false).await?;
        let bindings = run
            .current_bindings
            .iter()
            .filter(|binding| {
                spec.mounts
                    .iter()
                    .any(|attachment| attachment.is_data_binding_equal(&binding.config.attachment))
            })
            .cloned()
            .collect::<Vec<_>>();
        self.enqueue_mount_bindings(&supervisor, row, spec, &bindings, PassOptions::default())
            .await?;
        Ok(())
    }
}
