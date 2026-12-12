use firemage_orm::{mount_attachments, vms};
use sea_orm::{ConnectionTrait, QuerySelect, QueryTrait, Set, prelude::*};
use std::collections::BTreeSet;

pub async fn mount_references(
    db: &impl ConnectionTrait,
    id: &str,
) -> anyhow::Result<Vec<mount_attachments::Model>> {
    firemage_wire::ensure_asset_id(id)?;
    Ok(mount_attachments::Entity::find()
        .filter(mount_attachments::Column::MountId.eq(id))
        .all(db)
        .await?)
}

/// VM diagnostics remain private to each VM owner even when its mount is shared.
pub async fn mount_owned_attachment_ids(
    db: &impl ConnectionTrait,
    owner: &str,
    mount: &str,
) -> anyhow::Result<BTreeSet<String>> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(mount)?;
    Ok(vms::Entity::find()
        .select_only()
        .column(vms::Column::Id)
        .filter(vms::Column::OwnerId.eq(owner))
        .filter(
            vms::Column::Id.in_subquery(
                mount_attachments::Entity::find()
                    .select_only()
                    .column(mount_attachments::Column::VmId)
                    .filter(mount_attachments::Column::MountId.eq(mount))
                    .into_query(),
            ),
        )
        .into_tuple::<String>()
        .all(db)
        .await?
        .into_iter()
        .collect())
}

/// Fails when a VM outside `verified` references the mount, e.g. one defined during an update.
pub async fn ensure_mount_references_within(
    db: &impl ConnectionTrait,
    id: &str,
    verified: &BTreeSet<String>,
) -> anyhow::Result<()> {
    for vm in verified {
        firemage_wire::ensure_asset_id(vm)?;
    }
    firemage_errors::ensure_state!(
        mount_references(db, id)
            .await?
            .iter()
            .all(|reference| verified.contains(&reference.vm_id)),
        "mount attachments changed during the update; retry"
    );
    Ok(())
}

/// The VM spec is authoritative. This transactionally maintained index protects references.
pub(crate) async fn bind_vm_mounts(
    db: &impl ConnectionTrait,
    row: &vms::Model,
) -> anyhow::Result<()> {
    #[derive(serde::Deserialize)]
    struct Mounts {
        #[serde(default)]
        mounts: Vec<firemage_wire::AttachmentDefinition>,
    }
    let spec: Mounts = serde_json::from_str(&row.spec)?;
    firemage_wire::validate_mount_attachments(&spec.mounts)?;
    mount_attachments::Entity::delete_many()
        .filter(mount_attachments::Column::VmId.eq(&row.id))
        .exec(db)
        .await?;
    for attachment in &spec.mounts {
        let write = attachment.direction != firemage_mount_types::Direction::HostToVm;
        super::mount_for_use(db, &row.owner_id, &attachment.mount_id, write).await?;
        mount_attachments::ActiveModel {
            id: Set(uuid::Uuid::new_v4().to_string()),
            mount_id: Set(attachment.mount_id.clone()),
            vm_id: Set(row.id.clone()),
            guest_path: Set(attachment.guest_path.clone()),
            direction: Set(serde_json::to_string(&attachment.direction)?),
        }
        .insert(db)
        .await?;
    }
    Ok(())
}
