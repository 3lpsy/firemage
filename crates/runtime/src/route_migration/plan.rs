use super::{catalog::Catalog, resources};
use crate::Runtime;
use anyhow::Context;
use firemage_queries::{RouteMigrationChanges, RouteMigrationKind, RouteMigrationRow};
use firemage_wire::{MountDefinition, MountSource, ServerTrust, TrustConfiguration, VmSpec};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteMigrationPlan {
    pub version: u32,
    pub effective_before: firemage_config::Server,
    pub effective_after: firemage_config::Server,
    pub changes: RouteMigrationChanges,
}
impl Runtime {
    /// Planning is metadata-only and requires the engine's exclusive migration lock.
    pub async fn plan_outbound_migration(&self) -> anyhow::Result<RouteMigrationPlan> {
        let mut catalog = Catalog {
            existing: firemage_queries::upstream_proxies(&self.db, None).await?,
            planned: Vec::new(),
        };
        let mut after = self.config.clone();
        let mut changes = RouteMigrationChanges {
            proxies: Vec::new(),
            rows: Vec::new(),
            snapshots: Vec::new(),
        };
        for row in firemage_queries::egress_policies(&self.db, None).await? {
            let mut policy = serde_json::from_str(&row.spec)?;
            super::policy::rewrite(
                &mut catalog,
                &row.owner_id,
                &self.config,
                &mut after,
                &mut policy,
            )?;
            push(
                &mut changes,
                RouteMigrationKind::Policy,
                row.id,
                row.owner_id,
                row.spec,
                &policy,
            )?;
        }
        for row in firemage_queries::vms(&self.db, None).await? {
            firemage_errors::ensure_state!(
                matches!(row.state.as_str(), "defined" | "stopped" | "failed") && row.pid.is_none(),
                "stop all VMs before outbound migration"
            );
            let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
            if let Some(policy) = &mut spec.egress {
                super::policy::rewrite(
                    &mut catalog,
                    &row.owner_id,
                    &self.config,
                    &mut after,
                    policy,
                )?;
            }
            for asset in spec
                .kernel
                .iter_mut()
                .chain(spec.rootfs.iter_mut())
                .chain(spec.initrd.iter_mut())
                .chain(spec.drives.iter_mut().map(|drive| &mut drive.asset))
            {
                resources::asset(&mut catalog, &row.owner_id, &self.config, &mut after, asset)?;
            }
            push(
                &mut changes,
                RouteMigrationKind::Vm,
                row.id,
                row.owner_id,
                row.spec,
                &spec,
            )?;
        }
        let mounts = firemage_queries::migration_mounts(&self.db).await?;
        anyhow::ensure!(
            mounts.len() <= 100_000,
            "too many mounts for outbound migration"
        );
        for row in mounts {
            let mut definition: MountDefinition = serde_json::from_str(&row.spec)?;
            if let MountSource::S3 {
                upstream_proxy,
                connection,
                endpoint,
                ..
            } = &mut definition.source
                && connection.is_none()
            {
                let migrated = match upstream_proxy.take() {
                    Some(id) => catalog.connection(&row.owner_id, id)?,
                    None => catalog.legacy_default(&row.owner_id, &self.config, false)?,
                };
                resources::grant(
                    &mut after,
                    &row.owner_id,
                    &migrated,
                    &resources::hostname(endpoint)?,
                )?;
                *connection = Some(migrated);
            }
            push(
                &mut changes,
                RouteMigrationKind::Mount,
                row.id,
                row.owner_id,
                row.spec,
                &definition,
            )?;
        }
        let trusts = firemage_queries::migration_trusts(&self.db).await?;
        anyhow::ensure!(
            trusts.len() <= 100_000,
            "too many trusts for outbound migration"
        );
        for row in trusts {
            let mut trust: ServerTrust = serde_json::from_str(&row.spec)?;
            let changed = if let TrustConfiguration::Ssh {
                upstream_proxy_id,
                connection,
                host,
                ..
            } = &mut trust.configuration
            {
                if connection.is_none() {
                    *connection = Some(match upstream_proxy_id.take() {
                        Some(id) => catalog.connection(&row.owner_id, id)?,
                        None => catalog.legacy_default(&row.owner_id, &self.config, false)?,
                    });
                    resources::grant(
                        &mut after,
                        &row.owner_id,
                        connection
                            .as_ref()
                            .context("inherited route has no connection")?,
                        host,
                    )?;
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if changed {
                trust.generation = trust
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("trust generation exhausted"))?;
                push(
                    &mut changes,
                    RouteMigrationKind::Trust,
                    row.id,
                    row.owner_id,
                    row.spec,
                    &trust,
                )?;
            }
        }
        for row in firemage_queries::all_snapshots(&self.db).await? {
            let manifest: firemage_wire::SnapshotManifest = serde_json::from_str(&row.manifest)?;
            let Some(mut policy) = manifest.spec.egress else {
                continue;
            };
            let inherited = policy
                .http
                .iter()
                .flat_map(|http| &http.rules)
                .filter(|rule| rule.action == firemage_wire::RuleAction::Allow)
                .any(|rule| {
                    rule.connection.is_none()
                        && matches!(
                            rule.upstream,
                            None | Some(firemage_wire::UpstreamRoute::Default)
                        )
                })
                || policy.tunnels.iter().any(|tunnel| {
                    !matches!(
                        tunnel.destination,
                        firemage_wire::TunnelDestination::Unix { .. }
                    ) && tunnel.connection.is_none()
                        && matches!(
                            tunnel.upstream,
                            None | Some(firemage_wire::UpstreamRoute::Default)
                        )
                });
            // Uploaded archives lack the source host's effective inherited route.
            if inherited && row.source_vm_id.is_none() {
                continue;
            }
            super::policy::rewrite(
                &mut catalog,
                &row.owner_id,
                &self.config,
                &mut after,
                &mut policy,
            )?;
            changes
                .snapshots
                .push(firemage_queries::RouteMigrationSnapshot {
                    id: row.id,
                    owner: row.owner_id,
                    sha256: row.sha256,
                    manifest: row.manifest,
                    policy,
                });
        }
        super::oidc::rewrite(&mut catalog, &self.config, &mut after)?;
        after.outbound_configuration_version = Some(1);
        after.egress_upstream = None;
        after.outbound_proxy_owner = None;
        after.validate()?;
        changes.proxies = catalog.planned;
        Ok(RouteMigrationPlan {
            version: 1,
            effective_before: self.config.clone(),
            effective_after: after,
            changes,
        })
    }
}
fn push(
    changes: &mut RouteMigrationChanges,
    kind: RouteMigrationKind,
    id: String,
    owner: String,
    before: String,
    after: &impl serde::Serialize,
) -> anyhow::Result<()> {
    let after = serde_json::to_string(after)?;
    if serde_json::from_str::<serde_json::Value>(&before)?
        != serde_json::from_str::<serde_json::Value>(&after)?
    {
        anyhow::ensure!(
            changes.rows.len() < 100_000,
            "route migration exceeds resource limit"
        );
        changes.rows.push(RouteMigrationRow {
            kind,
            id,
            owner,
            before,
            after,
        });
    }
    Ok(())
}
