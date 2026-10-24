use firemage_mount_types::{AttachmentDefinition, Direction};
use firemage_orm::{mount_attachments, vms};
use sea_orm::{ConnectionTrait, IntoActiveModel, Set, prelude::*};

/// Removes `user`'s attachments of mount `id` that its grant no longer allows (all of them,
/// or only write directions after a downgrade), so the grantee's VMs never block the owner.
pub(crate) async fn detach_grantee(
    db: &impl ConnectionTrait,
    id: &str,
    user: &str,
    writes_only: bool,
) -> anyhow::Result<()> {
    let is_dropped = |attachment: &AttachmentDefinition| {
        attachment.mount_id == id && (!writes_only || attachment.direction != Direction::HostToVm)
    };
    for reference in super::mount_references(db, id).await? {
        let Some(vm) = vms::Entity::find_by_id(&reference.vm_id)
            .filter(vms::Column::OwnerId.eq(user))
            .one(db)
            .await?
        else {
            continue;
        };
        let direction: Direction = serde_json::from_str(&reference.direction)?;
        if writes_only && direction == Direction::HostToVm {
            continue;
        }
        // Rewrite only the mounts list so unrelated spec fields survive untouched.
        let mut spec: serde_json::Value = serde_json::from_str(&vm.spec)?;
        if let Some(mounts) = spec
            .get_mut("mounts")
            .and_then(serde_json::Value::as_array_mut)
        {
            let mut kept = Vec::new();
            for mount in mounts.drain(..) {
                let attachment: AttachmentDefinition = serde_json::from_value(mount.clone())?;
                if !is_dropped(&attachment) {
                    kept.push(mount);
                }
            }
            *mounts = kept;
        }
        let mut active = vm.into_active_model();
        active.spec = Set(serde_json::to_string(&spec)?);
        active.update(db).await?;
        mount_attachments::Entity::delete_by_id(reference.id)
            .exec(db)
            .await?;
    }
    Ok(())
}
