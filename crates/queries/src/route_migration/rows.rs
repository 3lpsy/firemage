use super::{RouteMigrationKind, RouteMigrationRow};
use firemage_orm::{egress_policies, managed_server_trust, mounts, vms};
use sea_orm::{ConnectionTrait, Set, prelude::*};

pub(super) async fn apply_row(
    db: &impl ConnectionTrait,
    change: &RouteMigrationRow,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(&change.id)?;
    firemage_wire::ensure_asset_id(&change.owner)?;
    match change.kind {
        RouteMigrationKind::Vm => {
            let row = vms::Entity::find_by_id(&change.id)
                .filter(vms::Column::OwnerId.eq(&change.owner))
                .one(db)
                .await?
                .ok_or(crate::NotFound("migration VM"))?;
            anyhow::ensure!(
                matches!(row.state.as_str(), "defined" | "stopped" | "failed") && row.pid.is_none(),
                "route migration requires stopped VMs"
            );
            anyhow::ensure!(
                row.spec == change.before,
                "VM changed after route migration planning"
            );
            let spec: firemage_wire::VmSpec = serde_json::from_str(&change.after)?;
            spec.validate()?;
            if let Some(policy) = &spec.egress {
                super::validation::policy(db, &change.owner, policy).await?;
            }
            for connection in spec.resource_connections() {
                super::validation::connection(db, &change.owner, connection).await?;
            }
            let mut active: vms::ActiveModel = row.into();
            active.spec = Set(change.after.clone());
            let row = active.update(db).await?;
            crate::egress_catalog::bind_vm_egress(db, &row).await?;
        }
        RouteMigrationKind::Policy => {
            let row = crate::egress_policy(db, &change.owner, &change.id).await?;
            anyhow::ensure!(
                row.spec == change.before,
                "policy changed after route migration planning"
            );
            let policy: firemage_wire::EgressPolicy = serde_json::from_str(&change.after)?;
            super::validation::policy(db, &change.owner, &policy).await?;
            let revision = row
                .revision
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("policy revision exhausted"))?;
            let mut active: egress_policies::ActiveModel = row.into();
            active.spec = Set(change.after.clone());
            active.revision = Set(revision);
            let row = active.update(db).await?;
            crate::egress_catalog::replace_policy_proxies(db, &row).await?;
        }
        RouteMigrationKind::Mount => {
            let row = mounts::Entity::find_by_id(&change.id)
                .filter(mounts::Column::OwnerId.eq(&change.owner))
                .one(db)
                .await?
                .ok_or(crate::NotFound("migration mount"))?;
            anyhow::ensure!(
                row.spec == change.before,
                "mount changed after route migration planning"
            );
            let definition: firemage_wire::MountDefinition = serde_json::from_str(&change.after)?;
            definition.ensure_valid().map_err(anyhow::Error::msg)?;
            if let firemage_wire::MountSource::S3 {
                connection,
                credential_provider,
                ..
            } = &definition.source
            {
                crate::credential_provider(db, &change.owner, credential_provider).await?;
                super::validation::connection(
                    db,
                    &change.owner,
                    connection
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("migration left a legacy mount route"))?,
                )
                .await?;
            }
            let revision = row
                .revision
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("mount revision exhausted"))?;
            let mut active: mounts::ActiveModel = row.into();
            active.spec = Set(change.after.clone());
            active.revision = Set(revision);
            active.update(db).await?;
        }
        RouteMigrationKind::Trust => {
            let row = managed_server_trust::Entity::find_by_id(&change.id)
                .filter(managed_server_trust::Column::OwnerId.eq(&change.owner))
                .one(db)
                .await?
                .ok_or(crate::NotFound("migration trust"))?;
            anyhow::ensure!(
                row.spec == change.before,
                "trust changed after route migration planning"
            );
            let trust: firemage_wire::ServerTrust = serde_json::from_str(&change.after)?;
            firemage_wire::TrustInput {
                alias: trust.alias.clone(),
                description: trust.description.clone(),
                configuration: trust.configuration.clone(),
                public_material_base64: None,
            }
            .validate()?;
            anyhow::ensure!(
                trust.id == row.id && trust.owner_id == row.owner_id && trust.alias == row.alias,
                "trust migration changed its identity"
            );
            if let Some(id) = trust.configuration.proxy_id() {
                crate::upstream_proxy(db, &change.owner, id).await?;
            }
            let generation = row
                .generation
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("trust generation exhausted"))?;
            anyhow::ensure!(
                u64::try_from(generation)? == trust.generation,
                "trust migration generation mismatch"
            );
            let mut active: managed_server_trust::ActiveModel = row.into();
            active.spec = Set(change.after.clone());
            active.generation = Set(generation);
            active.update(db).await?;
        }
    }
    Ok(())
}
