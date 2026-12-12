use crate::HardwareBroker;
use anyhow::{Result, ensure};
use firemage_runtime_host::DataDirectoryLock;
use std::{os::unix::fs::MetadataExt, sync::Arc};

/// Hardware authority is derived by the host and cannot be supplied in a request document.
#[derive(Clone)]
pub struct HardwareActor {
    pub(super) owner: String,
    instance: Arc<()>,
    local_lock: Option<Arc<DataDirectoryLock>>,
}

impl HardwareBroker<'_> {
    pub async fn hardware_actor(&self, user: &str) -> Result<HardwareActor> {
        firemage_wire::ensure_asset_id(user)?;
        let row = firemage_queries::user(self.host.db(), user).await?;
        firemage_errors::ensure_state!(!row.disabled, "hardware actor is disabled");
        Ok(HardwareActor {
            owner: user.into(),
            instance: self.hardware.instance.clone(),
            local_lock: None,
        })
    }

    /// Engine calls this with its retained exclusive data-directory lock.
    #[doc(hidden)]
    pub async fn hardware_actor_for_locked_engine(
        &self,
        owner: &str,
        lock: &Arc<DataDirectoryLock>,
    ) -> Result<HardwareActor> {
        ensure!(
            owner == firemage_queries::DIRECT_OWNER_ID,
            "local hardware authority requires the direct owner"
        );
        let expected = std::fs::metadata(self.host.config().data_dir().join("server.lock"))?;
        let actual = lock.file().metadata()?;
        ensure!(
            actual.is_file() && actual.dev() == expected.dev() && actual.ino() == expected.ino(),
            "hardware authority requires this engine's data-directory lock"
        );
        lock.file().try_lock().map_err(|_| {
            anyhow::anyhow!("hardware authority requires an exclusively locked engine")
        })?;
        let row = firemage_queries::user(self.host.db(), owner).await?;
        ensure!(
            row.disabled
                && !row.admin
                && row.password_hash.is_none()
                && row.oidc_subject.is_none()
                && row.oidc_issuer.is_none(),
            "local hardware owner must remain disabled and non-administrative"
        );
        Ok(HardwareActor {
            owner: owner.into(),
            instance: self.hardware.instance.clone(),
            local_lock: Some(lock.clone()),
        })
    }

    pub fn ensure_hardware_actor_instance(&self, actor: &HardwareActor) -> Result<()> {
        ensure!(
            Arc::ptr_eq(&actor.instance, &self.hardware.instance),
            "hardware actor belongs to another engine"
        );
        Ok(())
    }

    pub(crate) async fn is_hardware_administrator(&self, actor: &HardwareActor) -> Result<bool> {
        self.ensure_hardware_actor_instance(actor)?;
        if actor.local_lock.is_some() {
            actor
                .ensure_local_owner(self.host.db(), &actor.owner)
                .await?;
            Ok(true)
        } else {
            let row = firemage_queries::user(self.host.db(), &actor.owner).await?;
            firemage_errors::ensure_state!(!row.disabled, "hardware actor is disabled");
            Ok(row.admin)
        }
    }

    pub(super) async fn ensure_hardware_administrator(&self, actor: &HardwareActor) -> Result<()> {
        firemage_errors::ensure_permitted!(
            self.is_hardware_administrator(actor).await?,
            "administrator authority is required to manage hardware"
        );
        Ok(())
    }

    pub(super) async fn hardware_vm_row(
        &self,
        actor: &HardwareActor,
        id: &str,
    ) -> Result<firemage_orm::vms::Model> {
        firemage_wire::ensure_asset_id(id)?;
        if self.is_hardware_administrator(actor).await? && actor.local_lock.is_none() {
            firemage_queries::vms(self.host.db(), None)
                .await?
                .into_iter()
                .find(|row| row.id == id)
                .ok_or_else(|| firemage_queries::NotFound("VM").into())
        } else {
            firemage_queries::vm(self.host.db(), &actor.owner, id).await
        }
    }

    pub(super) async fn hardware_owner_scope<'a>(
        &self,
        actor: &'a HardwareActor,
    ) -> Result<Option<&'a str>> {
        Ok(if self.is_hardware_administrator(actor).await? {
            None
        } else {
            Some(&actor.owner)
        })
    }
}

impl HardwareActor {
    pub async fn ensure_local_owner(
        &self,
        db: &firemage_queries::DatabaseConnection,
        owner: &str,
    ) -> Result<()> {
        ensure!(
            owner == firemage_queries::DIRECT_OWNER_ID
                && self.owner == owner
                && self.local_lock.is_some(),
            "local resource authority unavailable"
        );
        let row = firemage_queries::user(db, owner).await?;
        ensure!(
            row.disabled
                && !row.admin
                && row.password_hash.is_none()
                && row.oidc_subject.is_none()
                && row.oidc_issuer.is_none(),
            "local hardware authority is unavailable"
        );
        Ok(())
    }
}
