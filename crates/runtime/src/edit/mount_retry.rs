use crate::Runtime;
use firemage_wire::{MountRetryOperation, MountRetryRequest, VmSpec};

impl Runtime {
    /// Queue an unchanged attachment through the durable live-edit recovery path.
    pub async fn retry_mount(
        &self,
        owner: &str,
        vm: &str,
        mount: &str,
        request: MountRetryRequest,
    ) -> anyhow::Result<MountRetryOperation> {
        firemage_queries::vm(&self.db, owner, vm).await?;
        let _retry = self.lock(&format!("mount-retry:{vm}")).await;
        let row = firemage_queries::vm(&self.db, owner, vm).await?;
        self.ensure_shutdown_not_pending(&row)?;
        let run = self
            .guest_mount_run_identity(&row)?
            .ok_or_else(|| anyhow::anyhow!("mount retry requires a compatible running guest"))?;
        anyhow::ensure!(
            row.state == "running" && run.phase == firemage_mount_types::MountRunPhase::Active,
            "mount retry requires an active running VM"
        );
        let binding = run
            .current_bindings
            .iter()
            .find(|binding| binding.config.attachment.mount_id == mount)
            .ok_or_else(|| anyhow::anyhow!("mount is not attached to this VM"))?;
        self.ensure_mount_access_current(owner, mount)?;
        let pending = self.update_journal(vm)?.filter(|journal| {
            journal.fields == ["mounts", "mount-retry"]
                && journal.generations.contains_key(mount)
                && row.pid == Some(journal.pid)
                && row.process_start.as_deref() == Some(journal.process_start.as_str())
        });
        let pending_generation = pending.as_ref().map(|journal| journal.generations[mount]);
        if !request
            .run_token
            .as_ref()
            .is_none_or(|token| token == &run.run_token)
            || !request.binding_generation.is_none_or(|generation| {
                generation == binding.generation || pending_generation == generation.checked_add(1)
            })
        {
            return Err(MountRetryConflict.into());
        }
        if let Some(journal) = pending {
            return Ok(MountRetryOperation {
                id: journal.id,
                vm_id: vm.into(),
                mount_id: mount.into(),
                run_token: run.run_token,
                binding_generation: journal.generations[mount],
            });
        }
        let (runtime, owner, vm, mount) = (
            self.clone(),
            owner.to_owned(),
            vm.to_owned(),
            mount.to_owned(),
        );
        let (accepted, receipt) = tokio::sync::oneshot::channel();
        crate::spawn_operation(async move {
            let mut accepted = Some(accepted);
            let result = async {
                let _catalog = runtime.lock("mount-catalog").await;
                let _vm = runtime.lock(&vm).await;
                let _admission = runtime.begin_live_update(&vm)?;
                runtime.ensure_no_pending_update(&vm)?;
                let row = firemage_queries::vm(&runtime.db, &owner, &vm).await?;
                runtime.ensure_shutdown_not_pending(&row)?;
                anyhow::ensure!(row.state == "running", "mount retry requires a running VM");
                let current = runtime
                    .guest_mount_run_identity(&row)?
                    .ok_or_else(|| anyhow::anyhow!("mount run disappeared"))?;
                if current != run {
                    return Err(MountRetryConflict.into());
                }
                let spec: VmSpec = serde_json::from_str(&row.spec)?;
                let mut selected = spec.clone();
                selected.mounts.retain(|binding| binding.mount_id == mount);
                runtime
                    .validate_mount_dependencies(&owner, &selected)
                    .await?;
                let mut journal = runtime
                    .new_update_journal(
                        &row,
                        &spec,
                        &spec,
                        vec!["mounts".into(), "mount-retry".into()],
                    )
                    .await?;
                let generation = current
                    .current_bindings
                    .iter()
                    .find(|binding| binding.config.attachment.mount_id == mount)
                    .and_then(|binding| binding.generation.checked_add(1))
                    .ok_or_else(|| anyhow::anyhow!("mount binding generation exhausted"))?;
                journal.generations.insert(mount.clone(), generation);
                runtime.save_update_journal(&journal)?;
                runtime
                    .live_mounts
                    .lock()
                    .expect("live mount updates")
                    .insert(vm.clone(), vec![mount.clone()]);
                let operation = MountRetryOperation {
                    id: journal.id.clone(),
                    vm_id: vm.clone(),
                    mount_id: mount.clone(),
                    run_token: current.run_token,
                    binding_generation: generation,
                };
                let _ = accepted.take().unwrap().send(Ok(operation));
                drop(_catalog);
                let result = runtime
                    .reconcile_mount_retry(&row, &spec, &mut journal)
                    .await;
                runtime
                    .live_mounts
                    .lock()
                    .expect("live mount updates")
                    .remove(&vm);
                if let Err(error) = &result {
                    journal.error = Some(format!("{error:#}"));
                    runtime.save_update_journal(&journal)?;
                }
                result
            }
            .await;
            if let Err(error) = result {
                tracing::warn!(vm=%vm, mount=%mount, error=%format_args!("{error:#}"), "mount retry failed");
                if let Some(accepted) = accepted {
                    let _ = accepted.send(Err(error));
                }
            }
        });
        receipt.await?
    }
}

#[derive(Debug)]
pub struct MountRetryConflict;
impl std::fmt::Display for MountRetryConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("mount binding changed; refresh before retrying")
    }
}
impl std::error::Error for MountRetryConflict {}
