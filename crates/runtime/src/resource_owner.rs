use crate::{HardwareActor, Runtime};

/// Retains only owner authority, avoiding a Runtime/egress connector ownership cycle.
#[derive(Clone)]
pub(crate) struct OwnerAuthority {
    db: firemage_queries::DatabaseConnection,
    local: Option<HardwareActor>,
}

impl OwnerAuthority {
    pub(crate) async fn ensure(&self, owner: &str) -> anyhow::Result<()> {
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

impl Runtime {
    pub(crate) fn resource_owner_authority(&self) -> anyhow::Result<OwnerAuthority> {
        if let Some(actor) = &self.local_resource_actor {
            self.ensure_hardware_actor_instance(actor)?;
        }
        Ok(OwnerAuthority {
            db: self.db.clone(),
            local: self.local_resource_actor.clone(),
        })
    }
}
