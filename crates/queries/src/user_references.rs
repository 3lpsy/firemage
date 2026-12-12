use firemage_orm::{
    credential_providers, egress_policies, file_assets, managed_identities, managed_server_trust,
    mounts, network_events, networks, service_maps, snapshots, upstream_proxies, vm_runs, vms,
};
use sea_orm::{ConnectionTrait, prelude::*};

/// Owned rows whose `users` foreign key restricts deletion; secrets and grants cascade.
pub(crate) async fn ensure_user_unreferenced(
    db: &impl ConnectionTrait,
    id: &str,
) -> anyhow::Result<()> {
    let counts = [
        (
            "managed credentials",
            count::<managed_identities::Entity, _>(db, managed_identities::Column::OwnerId, id)
                .await?,
        ),
        (
            "server trust",
            count::<managed_server_trust::Entity, _>(db, managed_server_trust::Column::OwnerId, id)
                .await?,
        ),
        (
            "VMs",
            count::<vms::Entity, _>(db, vms::Column::OwnerId, id).await?,
        ),
        (
            "VM runs",
            count::<vm_runs::Entity, _>(db, vm_runs::Column::OwnerId, id).await?,
        ),
        (
            "networks",
            count::<networks::Entity, _>(db, networks::Column::OwnerId, id).await?,
        ),
        (
            "uploaded assets",
            count::<file_assets::Entity, _>(db, file_assets::Column::OwnerId, id).await?,
        ),
        (
            "snapshots",
            count::<snapshots::Entity, _>(db, snapshots::Column::OwnerId, id).await?,
        ),
        (
            "mounts",
            count::<mounts::Entity, _>(db, mounts::Column::OwnerId, id).await?,
        ),
        (
            "network events",
            count::<network_events::Entity, _>(db, network_events::Column::OwnerId, id).await?,
        ),
        (
            "egress policies",
            count::<egress_policies::Entity, _>(db, egress_policies::Column::OwnerId, id).await?,
        ),
        (
            "upstream proxies",
            count::<upstream_proxies::Entity, _>(db, upstream_proxies::Column::OwnerId, id).await?,
        ),
        (
            "credential providers",
            count::<credential_providers::Entity, _>(db, credential_providers::Column::OwnerId, id)
                .await?,
        ),
        (
            "service maps",
            count::<service_maps::Entity, _>(db, service_maps::Column::OwnerId, id).await?,
        ),
    ];
    let held: Vec<_> = counts
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(label, _)| label)
        .collect();
    firemage_errors::ensure_state!(
        held.is_empty(),
        "remove the user's {} before deleting the user",
        held.join(", ")
    );
    Ok(())
}

async fn count<E, C>(db: &impl ConnectionTrait, column: C, id: &str) -> anyhow::Result<u64>
where
    E: EntityTrait,
    C: ColumnTrait,
    E::Model: Sync,
{
    Ok(E::find().filter(column.eq(id)).count(db).await?)
}
