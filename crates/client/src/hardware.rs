use crate::Client;
use firemage_wire::{
    HardwareDevice, HardwareDiscovery, HardwareEnroll, HardwareEventFilter, HardwareEventPage,
    HardwareInventory, HardwareRename, HardwareUpdate, VmHardware,
};

impl Client {
    pub async fn hardware_inventory(&self) -> anyhow::Result<HardwareInventory> {
        self.get("/v1/hardware").await
    }
    pub async fn hardware_device(&self, id: &str) -> anyhow::Result<HardwareDevice> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&format!("/v1/hardware/devices/{id}")).await
    }
    pub async fn enroll_hardware(&self, input: &HardwareEnroll) -> anyhow::Result<HardwareDevice> {
        self.post("/v1/hardware/devices", input).await
    }
    pub async fn rename_hardware(
        &self,
        id: &str,
        input: &HardwareRename,
    ) -> anyhow::Result<HardwareDevice> {
        firemage_wire::ensure_asset_id(id)?;
        self.request("PUT", &format!("/v1/hardware/devices/{id}"), Some(input))
            .await
    }
    pub async fn delete_hardware(&self, id: &str, revision: u64) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        self.delete(&format!("/v1/hardware/devices/{id}?revision={revision}"))
            .await?;
        Ok(())
    }
    pub async fn start_hardware_discovery(&self) -> anyhow::Result<HardwareDiscovery> {
        self.post("/v1/hardware/discovery", &serde_json::json!({}))
            .await
    }
    pub async fn hardware_discovery(&self, id: &str) -> anyhow::Result<HardwareDiscovery> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&format!("/v1/hardware/discovery/{id}")).await
    }
    pub async fn stop_hardware_discovery(&self, id: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        self.delete(&format!("/v1/hardware/discovery/{id}")).await?;
        Ok(())
    }
    pub async fn vm_hardware(&self, vm: &str) -> anyhow::Result<VmHardware> {
        firemage_wire::ensure_asset_id(vm)?;
        self.get(&format!("/v1/vms/{vm}/hardware")).await
    }
    pub async fn update_hardware(
        &self,
        vm: &str,
        input: &HardwareUpdate,
    ) -> anyhow::Result<VmHardware> {
        firemage_wire::ensure_asset_id(vm)?;
        input.desired.ensure_valid()?;
        self.request("PUT", &format!("/v1/vms/{vm}/hardware"), Some(input))
            .await
    }
    pub async fn hardware_events(
        &self,
        filter: &HardwareEventFilter,
    ) -> anyhow::Result<HardwareEventPage> {
        crate::response_json(
            self.authenticated_request("GET", "/v1/hardware/events")?
                .query(filter),
        )
        .await
    }
}
