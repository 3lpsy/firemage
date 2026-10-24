use super::state::{Active, Unlocked, Worker};
use crate::Runtime;
use firemage_wire::*;
pub(super) struct Activation<'a> {
    pub id: &'a str,
    pub strict: bool,
    pub revision: u64,
    pub bindings: Vec<(String, IdentityBindingInput)>,
    pub unlocked: Option<Unlocked<'a>>,
}

impl Runtime {
    pub(super) async fn activate_credential(
        &self,
        vm: &firemage_orm::vms::Model,
        spec: &VmSpec,
        input: Activation<'_>,
    ) -> anyhow::Result<Option<Active>> {
        self.ensure_resource_owner(&vm.owner_id).await?;
        let Activation {
            id,
            strict,
            revision,
            bindings,
            unlocked,
        } = input;
        let lease = {
            let _catalog = self.lock("managed-identities").await;
            self.credential_unlock_lease(vm, id, unlocked.map(|key| key.lease))
                .await?
        };
        let identity = self.managed_identity_runtime(&vm.owner_id, id).await?;
        anyhow::ensure!(identity.enabled, "credential is disabled");
        let now = firemage_queries::now();
        if let Some(cert) = &identity.active.certificate {
            anyhow::ensure!(
                cert.valid_after <= now && cert.valid_before > now,
                "credential certificate is outside its validity period"
            );
        }
        let configuration_hash = if identity.purpose == IdentityPurpose::HttpsClient {
            super::loading::tls_configuration_hash(
                &self.effective_egress(&vm.owner_id, spec).await?,
                id,
            )?
        } else {
            String::new()
        };
        let key = (vm.id.clone(), id.into(), strict);
        {
            let active = self.credential_runtime.active.lock().await;
            if unlocked.is_none()
                && active.get(&key).is_some_and(|active| {
                    active.owner == vm.owner_id
                        && active.generation == identity.generation
                        && active.configuration_hash == configuration_hash
                        && active.binding_revision == revision
                        && active.process_start == vm.process_start.clone().unwrap_or_default()
                        && active.worker.is_alive()
                        && active.unlock_token.as_deref()
                            == lease.as_ref().map(|lease| lease.token.as_str())
                        && active
                            .expires_at
                            .is_none_or(|at| at > std::time::Instant::now())
                })
            {
                return Ok(None);
            }
        }
        if identity.active.unlock_mode == UnlockMode::Manual && unlocked.is_none() {
            return Ok(None);
        }
        let previous = self
            .credential_runtime
            .active
            .lock()
            .await
            .get(&key)
            .map(|active| active.worker.clone());
        if let Some(worker) = previous {
            worker.stop().await;
        }
        let count = self
            .credential_runtime
            .active
            .lock()
            .await
            .iter()
            .filter(|(key, active)| key.0 == vm.id && active.worker.is_alive())
            .count();
        let limit = self
            .config
            .credential_workers
            .clone()
            .unwrap_or_default()
            .max_workers_per_vm;
        if count >= limit {
            return Err(super::state::Capacity.into());
        }
        let stored;
        let private = if let Some(key) = unlocked {
            key.material
        } else {
            stored = self
                .secrets()
                .await?
                .open_identity_material(
                    &vm.owner_id,
                    id,
                    identity.active.revision,
                    identity.purpose,
                )
                .await?;
            &stored
        };
        let (uid, gid) = self.credential_worker_identity()?;
        let (worker, trust_generations) = if identity.purpose == IdentityPurpose::HttpsClient {
            let certificate = self
                .credential_public(
                    &vm.owner_id,
                    &identity.active.public_material,
                    "certificate",
                )
                .await?
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "import the issued client certificate before granting HTTPS access"
                    )
                })?;
            let (targets, generations) =
                self.credential_tls_targets(&vm.owner_id, spec, id).await?;
            let worker = firemage_identity_tls::TlsWorker::launch(
                uid,
                gid,
                format!("credential-{id}"),
                firemage_identity_tls::KeyLoad {
                    private_key_pem: String::from_utf8(private.to_vec())?.into(),
                    certificate_pem: certificate,
                    targets,
                },
            )
            .await?;
            (Worker::Tls(worker), generations)
        } else {
            let (policies, generations) = self
                .credential_ssh_policies(&vm.owner_id, &identity, &bindings)
                .await?;
            let worker = firemage_identity_ssh::SshWorker::launch(
                uid,
                gid,
                format!("credential-{id}"),
                vec![firemage_identity_ssh::KeyLoad {
                    private_key: String::from_utf8(private.to_vec())?.into(),
                    policies,
                }],
            )
            .await?;
            (Worker::Ssh(worker), generations)
        };
        Ok(Some(Active {
            instance: uuid::Uuid::new_v4().to_string(),
            metadata: identity.clone(),
            owner: vm.owner_id.clone(),
            vm: vm.id.clone(),
            run: firemage_queries::active_run(&self.db, &vm.owner_id, &vm.id)
                .await?
                .map(|run| run.id),
            process_start: vm.process_start.clone().unwrap_or_default(),
            identity: id.into(),
            generation: identity.generation,
            require_host_bound: strict,
            configuration_hash,
            binding_revision: revision,
            trust_generations,
            worker,
            bindings: bindings.into_iter().map(|(id, _)| id).collect(),
            expires_at: lease.as_ref().and_then(|lease| lease.expires_at),
            unlock_token: lease.map(|lease| lease.token),
        }))
    }
}
