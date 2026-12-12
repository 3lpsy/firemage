use super::HardwareActor;
use crate::HardwareBroker;
use firemage_wire::{HardwareDevice, HardwareEnroll, HardwareInventory, HardwareRename};

impl HardwareBroker<'_> {
    pub async fn hardware_inventory(
        &self,
        actor: &HardwareActor,
    ) -> anyhow::Result<HardwareInventory> {
        let admin = self.is_hardware_administrator(actor).await?;
        let _catalog = self.host.lock("hardware-catalog").await;
        let scope = self.hardware_owner_scope(actor).await?;
        let observations = self.hardware_observations().await?;
        let mut devices = Vec::new();
        let references = self.hardware_references(scope).await?;
        for row in firemage_queries::hardware_devices(self.host.db(), scope).await? {
            devices.push(
                self.hardware_device_view(row, &observations, &references)
                    .await?,
            );
        }
        Ok(HardwareInventory {
            capabilities: self.hardware_capabilities(admin).await?,
            devices,
            observations: if admin { observations } else { Vec::new() },
        })
    }

    pub async fn hardware_device(
        &self,
        actor: &HardwareActor,
        id: &str,
    ) -> anyhow::Result<HardwareDevice> {
        self.is_hardware_administrator(actor).await?;
        let _catalog = self.host.lock("hardware-catalog").await;
        let scope = self.hardware_owner_scope(actor).await?;
        let row = firemage_queries::hardware_device(self.host.db(), scope, id).await?;
        self.hardware_device_view(
            row,
            &self.hardware_observations().await?,
            &self.hardware_references(scope).await?,
        )
        .await
    }

    pub async fn enroll_hardware(
        &self,
        actor: &HardwareActor,
        input: HardwareEnroll,
    ) -> anyhow::Result<HardwareDevice> {
        self.ensure_hardware_administrator(actor).await?;
        firemage_wire::ensure_alias("hardware alias", &input.alias)?;
        let _catalog = self.host.lock("hardware-catalog").await;
        let observations = self.hardware_observations().await?;
        let current = observations
            .iter()
            .find(|item| item.id == input.observation && item.revision == input.revision)
            .ok_or_else(|| {
                anyhow::anyhow!("hardware observation expired; refresh discovery before enrolling")
            })?;
        let devices = firemage_queries::hardware_devices(self.host.db(), None).await?;
        for row in devices {
            let identity: firemage_wire::HardwareIdentity = serde_json::from_str(&row.identity)?;
            anyhow::ensure!(
                identity != current.identity,
                "this hardware identity is already enrolled"
            );
        }
        let row = firemage_queries::insert_hardware_device(
            self.host.db(),
            &input.alias,
            &current.identity,
            current.lifetime,
            current.id,
        )
        .await?;
        self.hardware_device_view(row, &observations, &Default::default())
            .await
    }

    pub async fn rename_hardware(
        &self,
        actor: &HardwareActor,
        id: &str,
        input: HardwareRename,
    ) -> anyhow::Result<HardwareDevice> {
        self.ensure_hardware_administrator(actor).await?;
        let _catalog = self.host.lock("hardware-catalog").await;
        let previous = firemage_queries::hardware_device(self.host.db(), None, id).await?;
        firemage_wire::ensure_alias_change("hardware alias", &input.alias, Some(&previous.alias))?;
        let row = firemage_queries::rename_hardware_device(
            self.host.db(),
            id,
            input.revision,
            &input.alias,
        )
        .await?;
        self.hardware_device_view(
            row,
            &self.hardware_observations().await?,
            &self.hardware_references(None).await?,
        )
        .await
    }

    pub async fn delete_hardware(
        &self,
        actor: &HardwareActor,
        id: &str,
        revision: u64,
    ) -> anyhow::Result<()> {
        self.ensure_hardware_administrator(actor).await?;
        let _catalog = self.host.lock("hardware-catalog").await;
        firemage_queries::delete_hardware_device(self.host.db(), id, revision).await
    }

    pub async fn hardware_events(
        &self,
        actor: &HardwareActor,
        filter: &firemage_wire::HardwareEventFilter,
    ) -> anyhow::Result<firemage_wire::HardwareEventPage> {
        let scope = self.hardware_owner_scope(actor).await?;
        if let Some(device) = filter.device {
            firemage_queries::hardware_device(self.host.db(), scope, &device.to_string()).await?;
        }
        firemage_queries::hardware_events_scoped(self.host.db(), scope, filter).await
    }
}
