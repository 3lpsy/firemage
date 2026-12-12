use crate::CredentialRuntime;
use firemage_wire::*;

impl CredentialRuntime {
    pub async fn check_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityCheck,
    ) -> anyhow::Result<IdentityCheckResult> {
        ensure_identity_id(owner)?;
        ensure_identity_id(id)?;
        ensure_identity_id(&input.vm_id)?;
        ensure_identity_alias(&input.binding_alias)?;
        self.host.ensure_resource_owner(owner).await?;
        let identity = self.managed_identity(owner, id).await?;
        let bindings = self.vm_identity_bindings(owner, &input.vm_id).await?;
        let binding = bindings
            .bindings
            .iter()
            .find(|binding| {
                binding.input.alias == input.binding_alias && binding.input.identity_id == id
            })
            .ok_or_else(|| {
                firemage_errors::invalid!(
                    "this credential is not granted to the selected VM under that alias"
                )
            })?;
        firemage_errors::ensure_state!(
            binding.input.enabled && identity.enabled,
            "credential access is disabled"
        );
        if input.authenticate {
            return self
                .check_credential_authentication(owner, id, &input)
                .await;
        }
        let mut is_ready = binding.status == IdentityStatus::Ready;
        let mut host_bound_supported = None;
        let message = match identity.purpose {
            IdentityPurpose::SshAuth => {
                let ssh = binding
                    .input
                    .ssh
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("SSH binding is missing its host policy"))?;
                let (policies, _) = self
                    .credential_ssh_policies(
                        owner,
                        &identity,
                        &[(binding.id.clone(), binding.input.clone())],
                    )
                    .await?;
                let trust = self.server_trust(owner, &ssh.trust_id).await?;
                let stream = self
                    .connect_credential_ssh(owner, &trust.configuration)
                    .await?;
                host_bound_supported = firemage_identity_trust::probe_host_capability(
                    stream,
                    policies
                        .into_iter()
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("SSH binding is missing its host policy"))?,
                )
                .await?;
                if host_bound_supported == Some(false) && ssh.require_host_bound {
                    is_ready = false;
                    "Server trust is verified, but the server does not advertise host-bound SSH. This grant still requires it. Update the server or explicitly edit this grant to allow unbound authentication. No private credentials were offered."
                } else if host_bound_supported.is_none() && ssh.require_host_bound {
                    is_ready = false;
                    "Server trust is verified, but no SSH capability response arrived. Host-bound support is unknown; this grant's requirements are unchanged. Retry the check. No private credentials were offered."
                } else if host_bound_supported.is_none() && is_ready {
                    "Server trust is verified and the credential worker is ready. Host-bound support is unknown; this grant explicitly permits unbound authentication. No private credentials were offered; login has not been tested."
                } else if is_ready {
                    "Server trust and SSH capability negotiation succeeded. The credential worker is ready. No private credentials were offered; login has not been tested."
                } else {
                    "Server trust and SSH capability negotiation succeeded, but this VM's credential worker is not ready. Start the VM or unlock the credential. No private credentials were offered."
                }
            }
            IdentityPurpose::GitSigning => {
                if is_ready {
                    "The Git signing worker is ready. This check did not create a signature."
                } else {
                    "The Git signing worker is not ready. Start the VM or unlock the credential."
                }
            }
            IdentityPurpose::HttpsClient => {
                if is_ready {
                    "The HTTPS credential worker is ready. Use the authentication check to verify a server handshake and client certificate presentation."
                } else {
                    "The HTTPS credential worker is not ready. Check the certificate, egress rule, VM state and unlock status."
                }
            }
        };
        Ok(IdentityCheckResult {
            outcome: if is_ready { "ready" } else { "unavailable" }.into(),
            message: message.into(),
            host_bound_supported,
            client_certificate_presented: None,
        })
    }
}
