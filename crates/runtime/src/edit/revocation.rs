use super::journal::{durable_remove, durable_write};
use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_vm_log_layer::vm_span;
use firemage_wire::VmSpec;
use serde::{Deserialize, Serialize};
use tracing::Instrument;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Revocation {
    version: u32,
    owner: String,
    mount: String,
    user: String,
    write: Option<bool>,
    vms: Vec<String>,
}

impl Runtime {
    pub(crate) fn ensure_mount_access_current(
        &self,
        user: &str,
        mount: &str,
    ) -> anyhow::Result<()> {
        let path = self
            .config
            .data_dir()
            .join("mount-revocations")
            .join(format!("{mount}-{user}.json"));
        firemage_errors::ensure_state!(
            !path.try_exists()?,
            "mount grant revocation is incomplete; access remains blocked"
        );
        Ok(())
    }
    pub(crate) async fn revoke_mount_access(
        &self,
        owner: &str,
        mount: &str,
        user: &str,
        write: Option<bool>,
    ) -> anyhow::Result<()> {
        let (runtime, owner, mount, user) = (
            self.clone(),
            owner.to_owned(),
            mount.to_owned(),
            user.to_owned(),
        );
        crate::spawn_operation(async move {
            runtime
                .revoke_mount_access_owned(&owner, &mount, &user, write)
                .await
        })
        .await?
    }
    async fn revoke_mount_access_owned(
        &self,
        owner: &str,
        mount: &str,
        user: &str,
        write: Option<bool>,
    ) -> anyhow::Result<()> {
        firemage_queries::mount_owned(&self.db, owner, mount).await?;
        firemage_wire::ensure_asset_id(user)?;
        firemage_errors::ensure_valid!(owner != user, "the mount owner already has full access");
        let _revocation = self.lock(&format!("mount-revoke:{mount}:{user}")).await;
        let mut intent = Revocation {
            version: 1,
            owner: owner.into(),
            mount: mount.into(),
            user: user.into(),
            write,
            vms: Vec::new(),
        };
        let path = self
            .config
            .data_dir()
            .join("mount-revocations")
            .join(format!("{mount}-{user}.json"));
        // Block admission before collecting candidates that have not committed an attachment yet.
        durable_write(&path, &serde_json::to_vec(&intent)?)?;
        intent.vms = self.revocation_vms(&intent).await?;
        durable_write(&path, &serde_json::to_vec(&intent)?)?;
        for id in &intent.vms {
            let span = vm_span!(id, Config, mount = %mount);
            async {
                tracing::info!(user = %intent.user, write, "mount grant revoked; fencing transfers");
                self.cancel_live_update(id);
                self.cancel_mount_attachment(id, mount);
                self.fence_mount_transfers(id, Some(mount)).await
            }
            .instrument(span)
            .await?
        }
        let _catalog = self.lock("egress-catalog").await;
        let _mounts = self.lock("mount-catalog").await;
        let ids = self.finish_mount_revocation(&intent).await?;
        durable_remove(&path)?;
        drop(_mounts);
        drop(_catalog);
        let runtime = self.clone();
        crate::spawn_operation(async move {
            let _catalog = runtime.lock("egress-catalog").await;
            let _services = runtime.lock("service-maps").await;
            let _mounts = runtime.lock("mount-catalog").await;
            for id in ids {
                let _vm = runtime.lock(&id).await;
                let span = vm_span!(id, Config, mount = %intent.mount);
                if let Ok(row) = firemage_queries::vm(&runtime.db, &intent.user, &id).await
                    && let Err(error) = runtime.recover_live_update(&row).instrument(span).await
                {
                    tracing::warn!(vm = %id, mount = %intent.mount, %error, "revoked mount guest cleanup remains incomplete");
                }
            }
        });
        Ok(())
    }

    async fn revocation_vms(&self, intent: &Revocation) -> anyhow::Result<Vec<String>> {
        let pending = self.live_mounts.lock_checked("live mount updates")?.clone();
        let mut ids: std::collections::BTreeSet<String> = intent.vms.iter().cloned().collect();
        for row in firemage_queries::vms(&self.db, Some(&intent.user)).await? {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if spec
                .mounts
                .iter()
                .any(|binding| binding.mount_id == intent.mount)
                || pending
                    .get(&row.id)
                    .is_some_and(|mounts| mounts.contains(&intent.mount))
                || self.update_journal(&row.id)?.is_some_and(|journal| {
                    journal.generations.contains_key(&intent.mount)
                        || journal
                            .previous_mounts
                            .iter()
                            .any(|binding| binding.mount_id == intent.mount)
                })
            {
                ids.insert(row.id);
            }
        }
        Ok(ids.into_iter().collect())
    }
    async fn finish_mount_revocation(&self, intent: &Revocation) -> anyhow::Result<Vec<String>> {
        let mut intent = intent.clone();
        intent.vms = self.revocation_vms(&intent).await?;
        anyhow::ensure!(
            intent.version == 1 && intent.vms.len() <= 4096,
            "invalid mount revocation record"
        );
        for id in [&intent.owner, &intent.mount, &intent.user]
            .into_iter()
            .chain(intent.vms.iter())
        {
            firemage_wire::ensure_asset_id(id)?;
        }
        let mut guards = Vec::new();
        for id in &intent.vms {
            guards.push(self.lock(id).await);
        }
        // Preserve affected VM identities before the grant transaction removes their references.
        let path = self
            .config
            .data_dir()
            .join("mount-revocations")
            .join(format!("{}-{}.json", intent.mount, intent.user));
        durable_write(&path, &serde_json::to_vec(&intent)?)?;
        match intent.write {
            Some(write) => {
                firemage_queries::set_mount_grant(
                    &self.db,
                    &intent.owner,
                    &intent.mount,
                    &firemage_wire::MountGrant {
                        user_id: intent.user.clone(),
                        write,
                    },
                )
                .await?
            }
            None => {
                firemage_queries::revoke_mount_grant(
                    &self.db,
                    &intent.owner,
                    &intent.mount,
                    &intent.user,
                )
                .await?
            }
        }
        for id in &intent.vms {
            let Ok(row) = firemage_queries::vm(&self.db, &intent.user, id).await else {
                continue;
            };
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            // The database removed forbidden attachments atomically with the grant change.
            let existing = self.update_journal(id)?;
            let cleanup = if existing.is_none()
                && row.pid.is_some()
                && row.process_start.is_some()
                && matches!(row.state.as_str(), "running" | "paused" | "ready")
            {
                Some(
                    self.new_update_journal(&row, &spec, &spec, vec!["mounts".into()])
                        .await?,
                )
            } else {
                None
            };
            if let Some(mut journal) = existing.or(cleanup) {
                journal.after = firemage_wire::vm_spec_revision(&spec)?;
                journal.before = String::new();
                journal.generations.retain(|mount, _| {
                    spec.mounts.iter().any(|binding| &binding.mount_id == mount)
                });
                journal
                    .previous_mounts
                    .retain(|binding| binding.mount_id != intent.mount);
                journal.synchronized.retain(|mount| mount != &intent.mount);
                if !journal.fields.iter().any(|field| field == "mounts") {
                    journal.fields.push("mounts".into());
                }
                journal.error = Some(
                    "Mount access changed; Refresh to apply the remaining authorized configuration"
                        .into(),
                );
                self.save_update_journal(&journal)?;
                tracing::info!(vm = %id, log_source = "config", mount = %intent.mount, journal = %journal.id, "mount detach journaled after grant revocation");
            }
            self.untrack_mount_stream(id, &intent.mount);
            if let Some(streams) = self.mount_streams.lock().await.get_mut(id) {
                streams.retain(|mount| mount != &intent.mount);
            }
        }
        Ok(intent.vms)
    }

    pub(crate) async fn recover_mount_revocations(&self) -> anyhow::Result<()> {
        let directory = self.config.data_dir().join("mount-revocations");
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(".update-") {
                continue;
            }
            anyhow::ensure!(
                entry.file_type()?.is_file() && entry.metadata()?.len() <= 1024 * 1024,
                "invalid mount revocation file"
            );
            let intent: Revocation = serde_json::from_slice(&std::fs::read(entry.path())?)?;
            for id in &intent.vms {
                self.cancel_live_update(id);
                self.cancel_mount_attachment(id, &intent.mount);
                self.fence_mount_transfers(id, Some(&intent.mount)).await?
            }
            self.finish_mount_revocation(&intent).await?;
            durable_remove(&entry.path())?;
        }
        Ok(())
    }
}
