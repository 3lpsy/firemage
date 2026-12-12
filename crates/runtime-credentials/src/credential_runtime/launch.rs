use super::state::{Active, Unlocked, Worker};
use crate::CredentialRuntime;
use firemage_wire::*;
pub(super) struct Activation<'a> {
    pub id: &'a str,
    pub strict: bool,
    pub revision: u64,
    pub bindings: Vec<(String, IdentityBindingInput)>,
    pub unlocked: Option<Unlocked<'a>>,
}

impl CredentialRuntime {
    pub(super) async fn activate_credential(
        &self,
        vm: &firemage_orm::vms::Model,
        spec: &VmSpec,
        input: Activation<'_>,
    ) -> anyhow::Result<Option<Active>> {
        self.host.ensure_resource_owner(&vm.owner_id).await?;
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
        firemage_errors::ensure_state!(identity.enabled, "credential is disabled");
        let now = firemage_queries::now();
        if let Some(cert) = &identity.active.certificate {
            firemage_errors::ensure_state!(
                cert.valid_after <= now && cert.valid_before > now,
                "credential certificate is outside its validity period"
            );
        }
        let configuration_hash = if identity.purpose == IdentityPurpose::HttpsClient {
            super::loading::tls_configuration_hash(
                &self
                    .host
                    .platform()
                    .effective_egress(&vm.owner_id, spec)
                    .await?,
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
        // Only a pass that (re)starts a worker is a unit; the 5 s check above is not.
        let unit = firemage_trace_context::Unit::new(
            firemage_trace_context::Operation::WorkerCredentialRefresh,
        )
        .with_vm(&vm.id);
        unit.run_result(async {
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
                .config()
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
                    .host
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
            // One label per worker: a credential serves many VMs, each with its own worker.
            let instance = uuid::Uuid::new_v4().to_string();
            let label = format!("credential-{id}-{}", &instance[..8]);
            let vm_log = firemage_logging::WorkerVms::bind(
                "credential",
                label.clone(),
                firemage_vm_log_layer::VmLogSource::Credentials,
                [&vm.id],
            );
            let (worker, trust_generations) = if identity.purpose == IdentityPurpose::HttpsClient {
                let certificate = self
                    .credential_public(
                        &vm.owner_id,
                        &identity.active.public_material,
                        "certificate",
                    )
                    .await?
                    .ok_or_else(|| {
                        firemage_errors::conflict!(
                            "import the issued client certificate before granting HTTPS access"
                        )
                    })?;
                let (targets, generations) =
                    self.credential_tls_targets(&vm.owner_id, spec, id).await?;
                let worker = firemage_identity_tls::TlsWorker::launch(
                    uid,
                    gid,
                    label.clone(),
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
                    label.clone(),
                    vec![firemage_identity_ssh::KeyLoad {
                        private_key: String::from_utf8(private.to_vec())?.into(),
                        policies,
                    }],
                )
                .await?;
                (Worker::Ssh(worker), generations)
            };
            Ok(Some(Active {
                instance,
                metadata: identity.clone(),
                owner: vm.owner_id.clone(),
                vm: vm.id.clone(),
                run: firemage_queries::active_run(self.db(), &vm.owner_id, &vm.id)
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
                _vm_log: Some(vm_log),
            }))
        })
        .await
    }
}
