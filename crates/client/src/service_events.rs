use firemage_wire::{ServiceEventFilter, ServiceEventPage};

fn query(path: &str, filter: &ServiceEventFilter) -> anyhow::Result<String> {
    filter.ensure_valid()?;
    let mut url = reqwest::Url::parse("http://localhost/")?;
    url.set_path(path);
    for (key, value) in serde_json::to_value(filter)?
        .as_object()
        .into_iter()
        .flatten()
    {
        if !value.is_null() {
            let value = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            url.query_pairs_mut().append_pair(key, &value);
        }
    }
    Ok(format!(
        "{}{}",
        url.path(),
        url.query().map(|q| format!("?{q}")).unwrap_or_default()
    ))
}

impl super::Client {
    pub async fn service_events(
        &self,
        id: &str,
        filter: &ServiceEventFilter,
    ) -> anyhow::Result<ServiceEventPage> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&query(&format!("/v1/service-maps/{id}/events"), filter)?)
            .await
    }
    pub async fn vm_service_events(
        &self,
        id: &str,
        filter: &ServiceEventFilter,
    ) -> anyhow::Result<ServiceEventPage> {
        firemage_wire::ensure_asset_id(id)?;
        self.get(&query(&format!("/v1/vms/{id}/services/events"), filter)?)
            .await
    }
    pub async fn clear_service_events(&self, id: &str) -> anyhow::Result<u64> {
        firemage_wire::ensure_asset_id(id)?;
        let value: serde_json::Value = self
            .request(
                "DELETE",
                &format!("/v1/service-maps/{id}/events"),
                None::<&()>,
            )
            .await?;
        value["deleted"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("invalid service clear response"))
    }
}
