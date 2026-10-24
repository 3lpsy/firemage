use firemage_hardware_types::*;
use firemage_webui_provider_api::{get, request};
use serde::{Serialize, de::DeserializeOwned};

pub async fn read<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_value(get(path).await?).map_err(|error| error.to_string())
}

pub async fn mutate<T: Serialize, R: DeserializeOwned>(
    method: &str,
    path: &str,
    body: &T,
    csrf: &str,
) -> Result<R, String> {
    let value = serde_json::to_value(body).map_err(|error| error.to_string())?;
    serde_json::from_value(request(method, path, Some(value), csrf).await?)
        .map_err(|error| error.to_string())
}

pub async fn inventory() -> Result<HardwareInventory, String> {
    read("/v1/hardware").await
}

pub async fn vm(id: uuid::Uuid) -> Result<VmHardware, String> {
    read(&format!("/v1/vms/{id}/hardware")).await
}

pub async fn update(
    id: uuid::Uuid,
    value: &HardwareUpdate,
    csrf: &str,
) -> Result<VmHardware, String> {
    value
        .desired
        .ensure_valid()
        .map_err(|error| error.to_string())?;
    mutate("PUT", &format!("/v1/vms/{id}/hardware"), value, csrf).await
}
