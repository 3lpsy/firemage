use crate::{HardwareActor, HardwareBroker};

/// Retains only owner authority, avoiding a Runtime/egress connector ownership cycle.
#[derive(Clone)]
pub struct OwnerAuthority {
    db: firemage_queries::DatabaseConnection,
    local: Option<HardwareActor>,
}

impl OwnerAuthority {
    pub async fn ensure(&self, owner: &str) -> anyhow::Result<()> {
        if owner == firemage_queries::DIRECT_OWNER_ID
            && let Some(actor) = &self.local
        {
            return actor.ensure_local_owner(&self.db, owner).await;
        }
        anyhow::ensure!(
            !firemage_queries::user(&self.db, owner).await?.disabled,
            "resource credential owner is disabled"
        );
        Ok(())
    }
}

impl HardwareBroker<'_> {
    pub fn resource_owner_authority(
        &self,
        local: Option<&HardwareActor>,
    ) -> anyhow::Result<OwnerAuthority> {
        if let Some(actor) = local {
            self.ensure_hardware_actor_instance(actor)?;
        }
        Ok(OwnerAuthority {
            db: self.host.db().clone(),
            local: local.cloned(),
        })
    }
}
