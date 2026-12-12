use crate::CredentialRuntime;
use firemage_wire::*;
use std::collections::{BTreeMap, HashMap};

pub(super) fn trust_event(
    owner: &str,
    before: Option<&ServerTrust>,
    after: &ServerTrust,
) -> IdentityEvent {
    let old = before
        .map(|row| row.fingerprints.join(", "))
        .unwrap_or_default();
    let route = match &after.configuration {
        TrustConfiguration::Ssh { host, port, .. } => format!(
            "{host}:{port}, route {}",
            after.configuration.proxy_id().unwrap_or("Direct")
        ),
        TrustConfiguration::Tls { roots_mode } => format!("HTTPS roots {roots_mode:?}"),
    };
    IdentityEvent {
        id: uuid::Uuid::new_v4().to_string(),
        occurred_at: firemage_queries::now(),
        identity_id: None,
        identity_alias: None,
        vm_id: None,
        run_id: None,
        actor_id: Some(owner.into()),
        purpose: None,
        generation: after.generation,
        action: "trust-update".into(),
        outcome: "allowed".into(),
        reason: if before.is_some() {
            "explicit-replacement"
        } else {
            "created"
        }
        .into(),
        message: format!(
            "Trust {} ({}) at {route}; previous fingerprints [{old}]; approved fingerprints [{}].",
            after.alias,
            after.id,
            after.fingerprints.join(", ")
        ),
        fingerprint: None,
        remote_user: None,
        host_fingerprint: None,
        require_host_bound: None,
        destination_verified: false,
        duration_ms: 0,
        repeated: 1,
    }
}

impl CredentialRuntime {
    pub(crate) async fn credential_binding_events(
        &self,
        owner: &str,
        vm: &str,
        revision: u64,
        before: &[IdentityBindingInput],
        after: &[IdentityBindingInput],
    ) -> anyhow::Result<Vec<IdentityEvent>> {
        let before: BTreeMap<_, _> = before.iter().map(|row| (&row.alias, row)).collect();
        let after: BTreeMap<_, _> = after.iter().map(|row| (&row.alias, row)).collect();
        let mut events = Vec::new();
        for alias in before
            .keys()
            .chain(after.keys())
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
        {
            let old = before.get(alias).copied();
            let new = after.get(alias).copied();
            if old == new {
                continue;
            }
            let Some(binding) = new.or(old) else { continue };
            let identity = self.managed_identity(owner, &binding.identity_id).await?;
            let policy = |row: Option<&IdentityBindingInput>| match row {
                None => "absent".to_owned(),
                Some(row) => format!(
                    "credential={}, enabled={}, host-bound={}, trust={}, users={}",
                    row.identity_id,
                    row.enabled,
                    row.ssh
                        .as_ref()
                        .map(|ssh| if ssh.require_host_bound {
                            "required"
                        } else {
                            "off"
                        })
                        .unwrap_or("not-applicable"),
                    row.ssh
                        .as_ref()
                        .map(|ssh| ssh.trust_id.as_str())
                        .unwrap_or("none"),
                    row.ssh
                        .as_ref()
                        .map(|ssh| ssh.remote_users.join(","))
                        .unwrap_or_default()
                ),
            };
            events.push(IdentityEvent {
                id: uuid::Uuid::new_v4().to_string(),
                occurred_at: firemage_queries::now(),
                identity_id: Some(identity.id),
                identity_alias: Some(identity.alias),
                vm_id: Some(vm.into()),
                run_id: None,
                actor_id: Some(owner.into()),
                purpose: Some(binding.purpose),
                generation: identity.generation,
                action: "binding-update".into(),
                outcome: "allowed".into(),
                reason: if new.is_none() { "revoked" } else { "granted" }.into(),
                message: format!(
                    "VM binding {alias}, policy revision {revision}: previous [{}]; current [{}].",
                    policy(old),
                    policy(new)
                ),
                fingerprint: Some(identity.active.fingerprint),
                remote_user: None,
                host_fingerprint: None,
                require_host_bound: new
                    .and_then(|row| row.ssh.as_ref())
                    .map(|ssh| ssh.require_host_bound),
                destination_verified: false,
                duration_ms: 0,
                repeated: 1,
            });
        }
        Ok(events)
    }

    pub(crate) async fn observe_credential_host(
        &self,
        owner: &str,
        vm: &str,
        binding_id: &str,
        generations: &HashMap<String, u64>,
        fingerprint: &str,
        verified: bool,
    ) -> anyhow::Result<()> {
        let _catalog = self.lock("managed-identities").await;
        let (_, bindings) = firemage_queries::identity_bindings(self.db(), owner, vm).await?;
        let Some(binding) = bindings.iter().find(|row| row.id == binding_id) else {
            return Ok(());
        };
        let input: IdentityBindingInput = serde_json::from_str(&binding.spec)?;
        let Some(ssh) = input.ssh else {
            return Ok(());
        };
        let Some(generation) = generations.get(&ssh.trust_id) else {
            return Ok(());
        };
        firemage_queries::observe_server_trust(
            self.db(),
            owner,
            &ssh.trust_id,
            *generation,
            fingerprint,
            verified,
        )
        .await
    }
}
