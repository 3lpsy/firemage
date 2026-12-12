use crate::CredentialRuntime;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_wire::*;
use zeroize::Zeroizing;
impl CredentialRuntime {
    pub async fn lock_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityLock,
    ) -> anyhow::Result<()> {
        let runtime = self.clone();
        let owner = owner.to_owned();
        let id = id.to_owned();
        firemage_runtime_host::spawn_operation(async move {
            runtime
                .lock_managed_identity_inner(&owner, &id, input)
                .await
        })
        .await?
    }
    async fn lock_managed_identity_inner(
        &self,
        owner: &str,
        id: &str,
        input: IdentityLock,
    ) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(input.vm_ids.len() <= 128, "select at most 128 VMs");
        let _catalog = self.lock("managed-identities").await;
        self.managed_identity_runtime(owner, id).await?;
        let bindings = firemage_queries::identity_uses(self.db(), owner, id).await?;
        for vm in &input.vm_ids {
            firemage_queries::vm(self.db(), owner, vm).await?;
            firemage_errors::ensure_valid!(
                bindings.iter().any(|binding| &binding.vm_id == vm),
                "credential is not granted to this VM"
            );
        }
        let vms = if input.vm_ids.is_empty() {
            bindings
                .into_iter()
                .map(|binding| binding.vm_id)
                .collect::<std::collections::BTreeSet<_>>()
        } else {
            input.vm_ids.into_iter().collect()
        };
        let mut restrictions = Vec::with_capacity(vms.len());
        for vm in &vms {
            let row = firemage_queries::vm(self.db(), owner, vm).await?;
            restrictions.push(firemage_queries::CredentialRestriction {
                vm_id: row.id,
                process_start: row.process_start.unwrap_or_default(),
                unlock: None,
            });
        }
        firemage_queries::set_credential_restrictions(self.db(), owner, id, &restrictions).await?;
        self.credential_runtime
            .locked
            .lock()
            .await
            .extend(vms.iter().map(|vm| (vm.clone(), id.into())));
        self.credential_runtime
            .retain_unlock_leases(|vm, identity| identity != id || !vms.contains(vm))
            .await;
        self.fence_identity(owner, id, &vms.into_iter().collect::<Vec<_>>())
            .await?;
        Ok(())
    }
    pub async fn unlock_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityUnlock,
    ) -> anyhow::Result<()> {
        input.validate()?;
        let runtime = self.clone();
        let owner = owner.to_owned();
        let id = id.to_owned();
        firemage_runtime_host::spawn_operation(async move {
            runtime
                .unlock_managed_identity_inner(&owner, &id, input)
                .await
        })
        .await?
    }
    async fn unlock_managed_identity_inner(
        &self,
        owner: &str,
        id: &str,
        mut input: IdentityUnlock,
    ) -> anyhow::Result<()> {
        let _catalog = self.lock("managed-identities").await;
        let identity = self.managed_identity_runtime(owner, id).await?;
        firemage_errors::ensure_state!(identity.enabled, "credential is disabled");
        let bindings = firemage_queries::identity_uses(self.db(), owner, id).await?;
        let mut vms = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for vm in &input.vm_ids {
            firemage_errors::ensure_valid!(seen.insert(vm), "duplicate VM in unlock request");
            let row = firemage_queries::vm(self.db(), owner, vm).await?;
            firemage_errors::ensure_state!(
                row.state == "running" && bindings.iter().any(|binding| &binding.vm_id == vm),
                "unlock requires a running VM with a grant for this credential"
            );
            vms.push(row);
        }
        let stored = self
            .host
            .secrets()
            .await?
            .open_identity_material(owner, id, identity.active.revision, identity.purpose)
            .await?;
        let canonical = if identity.active.unlock_mode == UnlockMode::Manual {
            let certificate = self
                .credential_public(owner, &identity.active.public_material, "certificate")
                .await?;
            let request = firemage_identity_import::ImportRequest {
                replace_certificate: certificate.is_some(),
                purpose: identity.purpose,
                unlock_mode: UnlockMode::Manual,
                private_key_base64: Some(STANDARD.encode(&*stored).into()),
                passphrase: std::mem::take(&mut input.passphrase),
                certificate_base64: certificate.map(|value| STANDARD.encode(value)),
                generate: None,
                csr_subject: None,
            };
            let (uid, gid) = self.credential_worker_identity()?;
            let result = firemage_identity_import::Importer::new(uid, gid)?
                .import(&request)
                .await?;
            firemage_errors::ensure_valid!(
                result.fingerprint == identity.active.fingerprint,
                "unlocked credential does not match its published public key"
            );
            Zeroizing::new(STANDARD.decode(result.canonical_key_base64.expose())?)
        } else {
            stored
        };
        let deadline = input
            .lifetime_seconds
            .map(|seconds| std::time::Instant::now() + std::time::Duration::from_secs(seconds));
        let leases = self
            .register_credential_unlock(owner, id, &vms, deadline)
            .await?;
        self.fence_identity(
            owner,
            id,
            &vms.iter().map(|vm| vm.id.clone()).collect::<Vec<_>>(),
        )
        .await?;
        drop(_catalog);
        for (vm, lease) in vms.into_iter().zip(leases) {
            self.refresh_credentials_vm(
                &vm,
                Some(super::state::Unlocked {
                    identity: id,
                    material: &canonical,
                    lease: &lease,
                }),
            )
            .await;
            let workers = self
                .credential_runtime
                .active
                .lock()
                .await
                .values()
                .filter(|active| {
                    active.vm == vm.id
                        && active.identity == id
                        && active.generation == identity.generation
                        && active.unlock_token.as_deref() == Some(lease.token.as_str())
                        && active.worker.is_alive()
                })
                .map(|active| active.worker.clone())
                .collect::<Vec<_>>();
            anyhow::ensure!(
                !workers.is_empty(),
                "credential could not be activated; inspect the VM credential status"
            );
            let expected_groups = bindings
                .iter()
                .filter(|binding| binding.vm_id == vm.id)
                .map(|binding| serde_json::from_str::<IdentityBindingInput>(&binding.spec))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|binding| binding.enabled)
                .map(|binding| {
                    binding
                        .ssh
                        .as_ref()
                        .is_none_or(|ssh| ssh.require_host_bound)
                })
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            anyhow::ensure!(
                workers.len() == expected_groups,
                "credential activated only some bindings; inspect each binding's status and retry the unavailable modes"
            );
        }
        Ok(())
    }
}
