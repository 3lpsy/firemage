use crate::CredentialRuntime;
use firemage_wire::*;

/// Why a granted credential is unavailable while its VM is stopped.
pub(crate) const VM_NOT_RUNNING: &str =
    "The VM is not running; credential access starts when it boots.";

impl CredentialRuntime {
    pub async fn vm_identity_bindings(
        &self,
        owner: &str,
        vm: &str,
    ) -> anyhow::Result<VmIdentityBindings> {
        let row = firemage_queries::vm(self.db(), owner, vm).await?;
        let (revision, rows) = firemage_queries::identity_bindings(self.db(), owner, vm).await?;
        let mut bindings = Vec::with_capacity(rows.len());
        for binding in rows {
            let input: IdentityBindingInput = serde_json::from_str(&binding.spec)?;
            let identity = self
                .managed_identity_runtime(owner, &input.identity_id)
                .await?;
            let key = (
                vm.to_owned(),
                identity.id.clone(),
                input.ssh.as_ref().is_none_or(|ssh| ssh.require_host_bound),
            );
            let mut status = identity.status;
            let mut detail = identity.status_detail.clone();
            let mut next_retry_at = None;
            let mut is_unlock_denied = false;
            if !input.enabled {
                status = IdentityStatus::Disabled;
            } else if self
                .credential_runtime
                .locked
                .lock()
                .await
                .contains(&(vm.into(), identity.id.clone()))
            {
                status = IdentityStatus::Locked;
                is_unlock_denied = true;
                detail = Some(super::admission::UnlockFailure::Locked.to_string());
            } else if matches!(status, IdentityStatus::Ready | IdentityStatus::Locked) {
                let active = self.credential_runtime.active.lock().await;
                status = if let Some(active) = active.get(&key).filter(|active| {
                    active.owner == owner
                        && active.bindings.contains(&binding.id)
                        && active.generation == identity.generation
                        && active.binding_revision == revision
                        && active.process_start == row.process_start.clone().unwrap_or_default()
                        && active.worker.is_alive()
                }) {
                    if let Err(error) = self.credential_runtime.ensure_active_unlock(active).await {
                        is_unlock_denied = true;
                        detail = Some(error.to_string());
                        match error {
                            super::admission::UnlockFailure::Changed => IdentityStatus::Unavailable,
                            _ => IdentityStatus::Locked,
                        }
                    } else {
                        let published = input.purpose == IdentityPurpose::HttpsClient
                            || self
                                .credential_runtime
                                .projections
                                .lock()
                                .await
                                .get(vm)
                                .and_then(Option::as_ref)
                                .is_some_and(|projection| {
                                    projection.process_start == active.process_start
                                        && projection.revision == revision
                                        && projection.workers.get(&binding.id)
                                            == Some(&active.instance)
                                });
                        if published {
                            IdentityStatus::Ready
                        } else {
                            detail = Some("Preparing guest credential access.".into());
                            IdentityStatus::Unavailable
                        }
                    }
                } else if identity.active.unlock_mode == UnlockMode::Manual {
                    IdentityStatus::Locked
                } else {
                    if row.state != "running" {
                        detail = Some(VM_NOT_RUNNING.into());
                    }
                    IdentityStatus::Unavailable
                };
            }
            if !is_unlock_denied
                && let Some(error) = self
                    .credential_runtime
                    .failures
                    .lock()
                    .await
                    .get(&key)
                    .cloned()
            {
                detail = Some(error.detail);
                if status == IdentityStatus::Unavailable
                    || (error.projection && status == IdentityStatus::Ready)
                {
                    status = error.status;
                    next_retry_at = error.next_retry_at;
                }
            }
            let agent = input.purpose != IdentityPurpose::HttpsClient;
            bindings.push(IdentityBinding {
                id: binding.id,
                vm_id: vm.into(),
                revision,
                identity_alias: identity.alias,
                fingerprint: identity.active.fingerprint,
                status,
                status_detail: detail,
                agent_socket: agent
                    .then(|| format!("/run/firemage/credentials/{}/agent.sock", input.alias)),
                public_configuration: match input.purpose {
                    IdentityPurpose::SshAuth => {
                        Some(format!("/run/firemage/credentials/{}/config", input.alias))
                    }
                    IdentityPurpose::GitSigning if input.configure_git => Some(format!(
                        "/run/firemage/credentials/{}/gitconfig",
                        input.alias
                    )),
                    _ => None,
                },
                next_retry_at,
                input,
            });
        }
        Ok(VmIdentityBindings { revision, bindings })
    }
    pub async fn set_vm_identity_bindings(
        &self,
        owner: &str,
        vm: &str,
        input: IdentityBindingsUpdate,
    ) -> anyhow::Result<VmIdentityBindings> {
        self.set_vm_identity_bindings_pinned(owner, vm, input, &CredentialPins::default())
            .await
    }
    pub async fn set_vm_identity_bindings_pinned(
        &self,
        owner: &str,
        vm: &str,
        input: IdentityBindingsUpdate,
        pins: &CredentialPins,
    ) -> anyhow::Result<VmIdentityBindings> {
        let runtime = self.clone();
        let owner = owner.to_owned();
        let vm = vm.to_owned();
        let pins = pins.clone();
        firemage_runtime_host::spawn_operation(async move {
            runtime
                .set_vm_identity_bindings_inner(&owner, &vm, input, &pins)
                .await
        })
        .await?
    }
    async fn set_vm_identity_bindings_inner(
        &self,
        owner: &str,
        vm: &str,
        input: IdentityBindingsUpdate,
        pins: &CredentialPins,
    ) -> anyhow::Result<VmIdentityBindings> {
        let guard = self.lock("managed-identities").await;
        self.ensure_credential_pins(owner, pins).await?;
        let row = firemage_queries::vm(self.db(), owner, vm).await?;
        firemage_errors::ensure_valid!(
            input.bindings.len() <= 32,
            "a VM can have at most 32 credential bindings"
        );
        let (revision, previous) =
            firemage_queries::identity_bindings(self.db(), owner, vm).await?;
        if revision != input.revision {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let mut git = false;
        let mut aliases = std::collections::BTreeSet::new();
        for binding in &input.bindings {
            binding.validate()?;
            firemage_errors::ensure_valid!(
                aliases.insert(&binding.alias),
                "duplicate credential routing alias"
            );
            let identity = self
                .managed_identity_runtime(owner, &binding.identity_id)
                .await?;
            firemage_errors::ensure_valid!(
                identity.purpose == binding.purpose,
                "credential purpose does not match its binding"
            );
            if let Some(ssh) = &binding.ssh {
                let trust = self.server_trust(owner, &ssh.trust_id).await?;
                firemage_errors::ensure_valid!(
                    matches!(trust.configuration, TrustConfiguration::Ssh { .. }),
                    "SSH authentication requires SSH server trust"
                );
            }
            if binding.enabled && binding.configure_git {
                firemage_errors::ensure_valid!(
                    !git,
                    "only one credential may configure Git signing for a VM"
                );
                git = true;
            }
        }
        self.ensure_credential_binding_prerequisites(&row, &input.bindings)
            .await?;
        let state = self.lock(&format!("credential-state:{vm}")).await;
        let old = previous
            .iter()
            .map(|row| serde_json::from_str::<IdentityBindingInput>(&row.spec))
            .collect::<Result<Vec<_>, _>>()?;
        let before = binding_groups(&old)?;
        let after = binding_groups(&input.bindings)?;
        self.drain_credential_workers(|active| {
            let group = (active.identity.clone(), active.require_host_bound);
            active.vm == vm && before.get(&group) != after.get(&group)
        })
        .await;
        let events = self
            .credential_binding_events(owner, vm, revision + 1, &old, &input.bindings)
            .await?;
        firemage_queries::replace_identity_bindings_with_events(
            self.db(),
            owner,
            vm,
            &input,
            &events,
        )
        .await?;
        self.credential_runtime
            .retain_unlock_leases(|lease_vm, identity| {
                lease_vm != vm
                    || input
                        .bindings
                        .iter()
                        .any(|binding| binding.enabled && binding.identity_id == identity)
            })
            .await;
        for active in self
            .credential_runtime
            .active
            .lock()
            .await
            .values_mut()
            .filter(|active| active.vm == vm)
        {
            active.binding_revision = revision + 1;
        }
        drop(state);
        drop(guard);
        self.refresh_credentials_vm(&row, None).await;
        self.vm_identity_bindings(owner, vm).await
    }
    pub async fn ensure_credential_pins(
        &self,
        owner: &str,
        pins: &CredentialPins,
    ) -> anyhow::Result<()> {
        for (id, expected) in &pins.identities {
            let identity = self.managed_identity_runtime(owner, id).await?;
            firemage_errors::ensure_state!(
                &identity.active.fingerprint == expected,
                "credential changed after manifest validation; retry apply"
            );
        }
        for (id, expected) in &pins.trusts {
            let trust = self.server_trust(owner, id).await?;
            firemage_errors::ensure_state!(
                &trust.generation == expected,
                "server trust changed after manifest validation; retry apply"
            );
        }
        Ok(())
    }
}
fn binding_groups(
    bindings: &[IdentityBindingInput],
) -> anyhow::Result<std::collections::BTreeMap<(String, bool), std::collections::BTreeSet<String>>>
{
    let mut groups = std::collections::BTreeMap::<_, std::collections::BTreeSet<_>>::new();
    for binding in bindings.iter().filter(|binding| binding.enabled) {
        groups
            .entry((
                binding.identity_id.clone(),
                binding
                    .ssh
                    .as_ref()
                    .is_none_or(|ssh| ssh.require_host_bound),
            ))
            .or_default()
            .insert(serde_json::to_string(binding)?);
    }
    Ok(groups)
}
