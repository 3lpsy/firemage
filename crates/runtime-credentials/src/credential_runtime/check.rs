use super::state::Worker;
use crate::CredentialRuntime;
use firemage_wire::*;
static CHECKS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

impl CredentialRuntime {
    pub(crate) async fn check_credential_authentication(
        &self,
        owner: &str,
        id: &str,
        input: &IdentityCheck,
    ) -> anyhow::Result<IdentityCheckResult> {
        let _permit = CHECKS.try_acquire().map_err(|_| {
            firemage_errors::unavailable!("two credential checks are running; retry shortly")
        })?;
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            self.check_credential_authentication_inner(owner, id, input),
        )
        .await
        .map_err(|_| {
            firemage_errors::upstream!(
                "credential authentication check exceeded its 30 second total deadline"
            )
        })?
    }
    async fn check_credential_authentication_inner(
        &self,
        owner: &str,
        id: &str,
        input: &IdentityCheck,
    ) -> anyhow::Result<IdentityCheckResult> {
        let catalog = self.lock("managed-identities").await;
        self.host.ensure_resource_owner(owner).await?;
        let identity = self.managed_identity_runtime(owner, id).await?;
        firemage_errors::ensure_state!(identity.enabled, "credential is disabled");
        let vm = firemage_queries::vm(self.db(), owner, &input.vm_id).await?;
        firemage_errors::ensure_state!(
            vm.state == "running"
                && vm
                    .pid
                    .zip(vm.process_start.as_deref())
                    .is_some_and(|(pid, start)| firemage_runtime_process::is_alive(pid, start)),
            "connection checks require a running VM"
        );
        let bindings = self.vm_identity_bindings(owner, &input.vm_id).await?;
        let binding = bindings
            .bindings
            .into_iter()
            .find(|binding| {
                binding.input.identity_id == id && binding.input.alias == input.binding_alias
            })
            .ok_or_else(|| {
                firemage_errors::invalid!("credential is not granted under this VM alias")
            })?;
        firemage_errors::ensure_state!(
            binding.input.enabled && binding.status == IdentityStatus::Ready,
            "{}",
            binding
                .status_detail
                .as_deref()
                .unwrap_or("unlock the credential for this VM before testing authentication")
        );
        let strict = binding
            .input
            .ssh
            .as_ref()
            .is_none_or(|ssh| ssh.require_host_bound);
        let worker = {
            let active = self.credential_runtime.active.lock().await;
            let active = active
                .get(&(vm.id.clone(), id.into(), strict))
                .ok_or_else(|| anyhow::anyhow!("credential worker is unavailable"))?;
            self.credential_runtime.ensure_active_unlock(active).await?;
            active.worker.clone()
        };
        let result = match worker {
            #[cfg(test)]
            Worker::Test(_) => anyhow::bail!("test credential cannot authenticate"),
            Worker::Ssh(worker) if identity.purpose == IdentityPurpose::GitSigning => {
                let public = self
                    .credential_public(owner, &identity.active.public_material, "public-key")
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("credential public key is missing"))?;
                drop(catalog);
                firemage_identity_ssh::check_git(
                    &worker,
                    &binding.id,
                    &ssh_key::PublicKey::from_openssh(&public)?,
                )
                .await?;
                IdentityCheckResult { outcome:"verified".into(), message:"The credential signed a local Git-namespace challenge and its signature verified. No commit or remote command was created.".into(), host_bound_supported:None, client_certificate_presented:None }
            }
            Worker::Ssh(worker) => {
                let ssh = binding
                    .input
                    .ssh
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("SSH binding is missing its host policy"))?;
                let trust = self.server_trust(owner, &ssh.trust_id).await?;
                drop(catalog);
                let (policies, _) = self
                    .credential_ssh_policies(owner, &identity, &[(binding.id, binding.input)])
                    .await?;
                let policy = policies
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("SSH binding is missing its host policy"))?;
                let stream = self
                    .connect_credential_ssh(owner, &trust.configuration)
                    .await?;
                firemage_identity_ssh::check_ssh(&worker, &policy, stream).await?;
                IdentityCheckResult { outcome:"authenticated".into(), message:"The configured SSH server accepted this credential and username. No remote command or session channel was opened.".into(), host_bound_supported:strict.then_some(true), client_certificate_presented:None }
            }
            Worker::Tls(_) => {
                let spec: VmSpec = serde_json::from_str(&vm.spec)?;
                let policy = self
                    .host
                    .platform()
                    .effective_egress(owner, &spec)
                    .await?
                    .ok_or_else(|| firemage_errors::conflict!("VM has no egress policy"))?;
                let rules = policy
                    .http
                    .into_iter()
                    .flat_map(|http| http.rules)
                    .filter(|rule| {
                        rule.client_identity
                            .as_ref()
                            .is_some_and(|client| client.identity_id == id)
                    })
                    .collect::<Vec<_>>();
                firemage_errors::ensure_state!(
                    !rules.is_empty(),
                    "credential has no HTTPS rule in this VM's egress policy"
                );
                drop(catalog);
                let mut unique = std::collections::BTreeSet::new();
                let mut checks = tokio::task::JoinSet::new();
                for rule in rules {
                    let key = serde_json::to_string(&(
                        rule.upstream_host(&firemage_network_types::canonical_host(&rule.host)),
                        rule.port.unwrap_or(443),
                        &rule.client_identity,
                        &rule.allowed_ips,
                        &rule.upstream,
                    ))?;
                    if !unique.insert(key) {
                        continue;
                    }
                    if checks.len() == 4
                        && let Some(result) = checks.join_next().await
                    {
                        result??;
                    }
                    let runtime = self.clone();
                    let owner = owner.to_owned();
                    let vm = vm.id.clone();
                    checks.spawn(async move {
                        let connector = super::tls::Connector {
                            db: runtime.db().clone(),
                            authority: runtime.host.resource_owner_authority()?,
                            state: runtime.credential_runtime.clone(),
                        };
                        let secrets = runtime.host.secrets().await?.scoped(owner);
                        firemage_egress_proxy::check_client_identity(
                            &vm, &rule, &secrets, &connector,
                        )
                        .await
                    });
                }
                while let Some(result) = checks.join_next().await {
                    result??;
                }
                IdentityCheckResult { outcome:"presented".into(), message:"TLS handshakes completed for this credential's configured HTTPS destinations and presented its client certificate. No HTTP request was sent; application authorization was not tested.".into(), host_bound_supported:None, client_certificate_presented:Some(true) }
            }
        };
        Ok(result)
    }
}
