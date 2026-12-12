use crate::CredentialRuntime;
use firemage_wire::*;
use std::collections::BTreeSet;

impl CredentialRuntime {
    pub async fn managed_identities(&self, owner: &str) -> anyhow::Result<Vec<ManagedIdentity>> {
        let overview = firemage_queries::identity_overview(self.db(), owner).await?;
        let mut items = Vec::new();
        for row in firemage_queries::managed_identities(self.db(), owner).await? {
            items.push(self.identity_view(row, &overview).await?);
        }
        Ok(items)
    }

    pub async fn managed_identity(&self, owner: &str, id: &str) -> anyhow::Result<ManagedIdentity> {
        let row = firemage_queries::managed_identity(self.db(), owner, id).await?;
        let overview = firemage_queries::identity_overview(self.db(), owner).await?;
        self.identity_view(row, &overview).await
    }

    // Admission needs current authority metadata, not catalog-wide usage and reuse statistics.
    pub(crate) async fn managed_identity_runtime(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<ManagedIdentity> {
        let row = firemage_queries::managed_identity(self.db(), owner, id).await?;
        self.identity_view(row, &firemage_queries::IdentityOverview::default())
            .await
    }

    pub(super) async fn identity_view(
        &self,
        row: firemage_orm::managed_identities::Model,
        overview: &firemage_queries::IdentityOverview,
    ) -> anyhow::Result<ManagedIdentity> {
        let purpose: IdentityPurpose = serde_json::from_value(row.purpose.into())?;
        let active = match overview
            .revisions
            .get(&(row.id.clone(), row.active_revision))
        {
            Some(active) => active.clone(),
            None => {
                // Rotation retains immutable revisions, so this response can finish on its snapshot.
                let revision = firemage_queries::managed_identity_revision(
                    self.db(),
                    &row.owner_id,
                    &row.id,
                    row.active_revision.try_into()?,
                )
                .await?;
                serde_json::from_str(&revision.metadata)?
            }
        };
        let (mut status, status_detail) =
            basic_status(row.enabled, purpose, &active, firemage_queries::now());
        if status == IdentityStatus::Locked
            && let Some(live) = self.live_identity_status(&row.owner_id, &row.id).await
        {
            status = live;
        }
        let vm_count = overview.vms.get(&row.id).map_or(0, |vms| vms.len()) as u64;
        let reused_by = overview
            .fingerprints
            .get(if active.public_key_digest.is_empty() {
                &active.fingerprint
            } else {
                &active.public_key_digest
            })
            .into_iter()
            .flatten()
            .filter(|(id, _)| id != &row.id)
            .map(|(_, alias)| alias.clone())
            .collect();
        let last_used_at = overview.last_used.get(&row.id).copied();
        Ok(ManagedIdentity {
            id: row.id,
            owner_id: row.owner_id,
            alias: row.alias,
            description: row.description,
            purpose,
            enabled: row.enabled,
            generation: row.generation.try_into()?,
            active,
            status,
            status_detail,
            vm_count,
            last_used_at,
            reused_by,
        })
    }

    pub async fn managed_identity_usage(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<Vec<IdentityUsage>> {
        let identity = self.managed_identity(owner, id).await?;
        let uses = firemage_queries::identity_uses(self.db(), owner, id).await?;
        let mut result = Vec::new();
        for vm in uses
            .into_iter()
            .map(|binding| binding.vm_id)
            .collect::<BTreeSet<_>>()
        {
            let row = firemage_queries::vm(self.db(), owner, &vm).await?;
            let bindings = self.vm_identity_bindings(owner, &vm).await?.bindings;
            let same_key_opt_out = bindings.iter().any(|binding| {
                binding.fingerprint == identity.active.fingerprint
                    && binding
                        .input
                        .ssh
                        .as_ref()
                        .is_some_and(|ssh| !ssh.require_host_bound)
            });
            for binding in bindings
                .into_iter()
                .filter(|binding| binding.input.identity_id == id)
            {
                result.push(IdentityUsage {
                    vm_id: vm.clone(),
                    vm_name: row.name.clone(),
                    binding,
                    same_key_opt_out,
                });
            }
        }
        Ok(result)
    }
}

pub(super) fn basic_status(
    enabled: bool,
    purpose: IdentityPurpose,
    active: &IdentityRevision,
    now: i64,
) -> (IdentityStatus, Option<String>) {
    if !enabled {
        return (IdentityStatus::Disabled, None);
    }
    if let Some(cert) = &active.certificate {
        if cert.valid_after > now {
            return (
                IdentityStatus::NotYetValid,
                Some("The certificate is not valid yet.".into()),
            );
        }
        if cert.valid_before <= now {
            return (
                IdentityStatus::Expired,
                Some("The certificate has expired. Import a replacement certificate.".into()),
            );
        }
    } else if purpose == IdentityPurpose::HttpsClient {
        return (
            IdentityStatus::Unavailable,
            Some("Download the CSR and import the certificate issued for this key.".into()),
        );
    }
    if active.unlock_mode == UnlockMode::Manual {
        (IdentityStatus::Locked, None)
    } else {
        (IdentityStatus::Ready, None)
    }
}
