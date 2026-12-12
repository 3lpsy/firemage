use crate::backend::Backend;
use firemage_wire::{
    HardwareDevice, HardwareDiscovery, HardwareEnroll, HardwareEventFilter, HardwareEventPage,
    HardwareInventory, HardwareRename, HardwareUpdate, VmHardware,
};

impl Backend {
    pub async fn hardware_inventory(&self) -> anyhow::Result<HardwareInventory> {
        match self {
            Self::Remote(client) => client.hardware_inventory().await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .hardware()
                    .hardware_inventory(&direct.engine.hardware_actor(&direct.owner).await?)
                    .await
            }
        }
    }
    pub async fn hardware_device(&self, id: &str) -> anyhow::Result<HardwareDevice> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.hardware_device(id).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .hardware()
                    .hardware_device(&direct.engine.hardware_actor(&direct.owner).await?, id)
                    .await
            }
        }
    }
    pub async fn enroll_hardware(&self, input: HardwareEnroll) -> anyhow::Result<HardwareDevice> {
        match self {
            Self::Remote(client) => client.enroll_hardware(&input).await,
            Self::Direct(direct) => {
                let device = direct
                    .runtime()
                    .hardware()
                    .enroll_hardware(&direct.engine.hardware_actor(&direct.owner).await?, input)
                    .await?;
                direct
                    .record("hardware.enroll", &device.id.to_string())
                    .await?;
                Ok(device)
            }
        }
    }
    pub async fn rename_hardware(
        &self,
        id: &str,
        input: HardwareRename,
    ) -> anyhow::Result<HardwareDevice> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.rename_hardware(id, &input).await,
            Self::Direct(direct) => {
                let device = direct
                    .runtime()
                    .hardware()
                    .rename_hardware(
                        &direct.engine.hardware_actor(&direct.owner).await?,
                        id,
                        input,
                    )
                    .await?;
                direct.record("hardware.rename", id).await?;
                Ok(device)
            }
        }
    }
    pub async fn delete_hardware(&self, id: &str, revision: u64) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.delete_hardware(id, revision).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .hardware()
                    .delete_hardware(
                        &direct.engine.hardware_actor(&direct.owner).await?,
                        id,
                        revision,
                    )
                    .await?;
                direct.record("hardware.delete", id).await
            }
        }
    }
    pub async fn start_hardware_discovery(&self) -> anyhow::Result<HardwareDiscovery> {
        match self {
            Self::Remote(client) => client.start_hardware_discovery().await,
            Self::Direct(direct) => {
                let scan = direct
                    .runtime()
                    .hardware()
                    .start_hardware_discovery(&direct.engine.hardware_actor(&direct.owner).await?)
                    .await?;
                direct
                    .record("hardware.discover", &scan.id.to_string())
                    .await?;
                Ok(scan)
            }
        }
    }
    pub async fn hardware_discovery(&self, id: &str) -> anyhow::Result<HardwareDiscovery> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.hardware_discovery(id).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .hardware()
                    .hardware_discovery(&direct.engine.hardware_actor(&direct.owner).await?, id)
                    .await
            }
        }
    }
    pub async fn stop_hardware_discovery(&self, id: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(client) => client.stop_hardware_discovery(id).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .hardware()
                    .stop_hardware_discovery(
                        &direct.engine.hardware_actor(&direct.owner).await?,
                        id,
                    )
                    .await?;
                direct.record("hardware.discovery-stop", id).await
            }
        }
    }
    pub async fn vm_hardware(&self, vm: &str) -> anyhow::Result<VmHardware> {
        firemage_wire::ensure_asset_id(vm)?;
        match self {
            Self::Remote(client) => client.vm_hardware(vm).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .hardware()
                    .vm_hardware(&direct.engine.hardware_actor(&direct.owner).await?, vm)
                    .await
            }
        }
    }
    pub async fn update_hardware(
        &self,
        vm: &str,
        input: HardwareUpdate,
    ) -> anyhow::Result<VmHardware> {
        firemage_wire::ensure_asset_id(vm)?;
        input.desired.ensure_valid()?;
        match self {
            Self::Remote(client) => client.update_hardware(vm, &input).await,
            Self::Direct(direct) => {
                let status = direct
                    .runtime()
                    .hardware()
                    .update_hardware(
                        &direct.engine.hardware_actor(&direct.owner).await?,
                        vm,
                        input,
                    )
                    .await?;
                direct.record("vm.hardware", vm).await?;
                Ok(status)
            }
        }
    }
    pub async fn hardware_events(
        &self,
        filter: &HardwareEventFilter,
    ) -> anyhow::Result<HardwareEventPage> {
        match self {
            Self::Remote(client) => client.hardware_events(filter).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .hardware()
                    .hardware_events(&direct.engine.hardware_actor(&direct.owner).await?, filter)
                    .await
            }
        }
    }
}
