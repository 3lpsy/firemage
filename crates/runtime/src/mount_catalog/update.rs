use crate::Runtime;
use firemage_wire::{MountDefinition, MountUpdate};

impl Runtime {
    /// Filter-only changes apply live; other changes require every attached VM to be stopped.
    pub async fn update_mount(
        &self,
        owner: &str,
        id: &str,
        input: MountUpdate,
    ) -> anyhow::Result<firemage_orm::mounts::Model> {
        // A client disconnect cannot abandon a VM refresh or the worker shutdown midway.
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        crate::spawn_operation(async move { runtime.update_mount_inner(&owner, &id, input).await })
            .await?
    }

    async fn update_mount_inner(
        &self,
        owner: &str,
        id: &str,
        mut input: MountUpdate,
    ) -> anyhow::Result<firemage_orm::mounts::Model> {
        let _catalog = self.lock("mount-catalog").await;
        let previous = firemage_queries::mount_owned(&self.db, owner, id).await?;
        self.ensure_mount_catalog_ready(id)?;
        if u64::try_from(previous.revision)? != input.revision {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let name = &input.definition.name;
        firemage_wire::ensure_alias_change("mount name", name, Some(&previous.name))?;
        let identity = self
            .validate_mount_source(owner, &mut input.definition)
            .await?;
        firemage_errors::ensure_valid!(
            identity == previous.source_identity,
            "mount source identity cannot change; create a new mount"
        );
        if serde_json::from_str::<MountDefinition>(&previous.spec)? == input.definition {
            return Ok(previous);
        }
        self.ensure_mount_source_unique(
            &input.definition,
            &identity,
            Some(id),
            &firemage_queries::mounts_all(&self.db).await?,
        )?;
        let before: MountDefinition = serde_json::from_str(&previous.spec)?;
        let allow_live = super::ignore_update::is_ignore_only(&before, &input.definition);
        self.update_mount_ignores(previous, input, allow_live).await
    }
}
