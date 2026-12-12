use crate::Runtime;
use firemage_wire::{MountDefinition, Vm, VmSpec};

impl Runtime {
    pub async fn create_mount(
        &self,
        owner: &str,
        mut definition: MountDefinition,
    ) -> anyhow::Result<firemage_orm::mounts::Model> {
        firemage_wire::ensure_alias("mount name", &definition.name)?;
        let _guard = self.lock("mount-catalog").await;
        let identity = self.validate_mount_source(owner, &mut definition).await?;
        let mounts = firemage_queries::mounts_all(&self.db).await?;
        firemage_errors::ensure_state!(
            mounts.len() < self.config.mount_policy().mount_limit(),
            "host mount limit reached"
        );
        self.ensure_mount_source_unique(&definition, &identity, None, &mounts)?;
        firemage_queries::insert_mount(&self.db, owner, &definition, &identity).await
    }
    pub async fn delete_mount(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let _guard = self.lock("mount-catalog").await;
        let _configuration = self.lock(&format!("mount-config:{id}")).await;
        self.stop_mount_worker(owner, id).await?;
        firemage_queries::delete_mount(&self.db, owner, id).await?;
        self.delete_mount_private_state(id).await
    }
    pub async fn validate_mount_dependencies(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        firemage_wire::validate_mount_attachments(&spec.mounts)?;
        for attachment in &spec.mounts {
            self.ensure_mount_access_current(owner, &attachment.mount_id)?;
            let write = attachment.direction != firemage_mount_types::Direction::HostToVm;
            let row = firemage_queries::mount_for_use(&self.db, owner, &attachment.mount_id, write)
                .await?;
            let mut definition: MountDefinition = serde_json::from_str(&row.spec)?;
            let identity = self
                .validate_mount_source(&row.owner_id, &mut definition)
                .await?;
            firemage_errors::ensure_state!(
                identity == row.source_identity,
                "mount source identity changed; recreate the mount"
            );
        }
        Ok(())
    }
    pub async fn assign_mounts(
        &self,
        owner: &str,
        id: &str,
        input: firemage_wire::MountAttachments,
    ) -> anyhow::Result<Vm> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        crate::spawn_operation(async move { runtime.assign_mounts_inner(&owner, &id, input).await })
            .await?
    }
    async fn assign_mounts_inner(
        &self,
        owner: &str,
        id: &str,
        input: firemage_wire::MountAttachments,
    ) -> anyhow::Result<Vm> {
        let _catalog = self.lock("egress-catalog").await;
        let _services = self.lock("service-maps").await;
        let _mounts = self.lock("mount-catalog").await;
        let _guard = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
        if let Some(expected) = input.expected {
            firemage_errors::ensure_state!(
                expected.mounts == spec.mounts && expected.mount_init == spec.mount_init,
                "VM mounts changed; reload before saving"
            );
        }
        spec.mounts = input.mounts;
        if let Some(enabled) = input.managed_init {
            spec.mount_init = enabled.then_some(firemage_wire::MountInit::ManagedV1);
        }
        self.update_locked(owner, id, spec).await
    }
    pub async fn grant_mount(
        &self,
        owner: &str,
        id: &str,
        grant: &firemage_wire::MountGrant,
    ) -> anyhow::Result<()> {
        if grant.write {
            self.ensure_mount_access_current(&grant.user_id, id)?;
            let _guard = self.lock("mount-catalog").await;
            firemage_queries::set_mount_grant(&self.db, owner, id, grant).await
        } else {
            self.revoke_mount_access(owner, id, &grant.user_id, Some(false))
                .await
        }
    }
    pub async fn revoke_mount(&self, owner: &str, id: &str, user: &str) -> anyhow::Result<()> {
        self.revoke_mount_access(owner, id, user, None).await
    }
}
