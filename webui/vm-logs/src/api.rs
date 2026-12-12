use crate::{filters::LogFilters, lines::PAGE_SIZE};
use firemage_webui_provider_api::{encode, get, request};
use firemage_wire_vm_log::{VmLogOrder, VmLogPage, VmLogSummary};
use serde::de::DeserializeOwned;

fn base(id: &str) -> String {
    format!("/v1/vms/{}/vm-logs", encode(id))
}

async fn read<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    let value = get(path).await?;
    serde_json::from_value(value).map_err(|_| "Unexpected VM log response.".to_owned())
}

/// The newest page matching `filters`, or the page older than `before`. Reads always run
/// newest first; the view orders the lines itself.
pub async fn page(
    id: &str,
    filters: &LogFilters,
    before: Option<u64>,
) -> Result<VmLogPage, String> {
    let newest_first = LogFilters {
        order: VmLogOrder::Desc,
        ..filters.clone()
    };
    let cursor = before
        .map(|seq| format!("&before={seq}"))
        .unwrap_or_default();
    let query = newest_first.api_query();
    read(&format!("{}?{query}&limit={PAGE_SIZE}{cursor}", base(id))).await
}

/// Counts matching `filters`; `None` counts the whole log.
pub async fn summary(id: &str, filters: Option<&LogFilters>) -> Result<VmLogSummary, String> {
    let query = filters.map(LogFilters::api_query).unwrap_or_default();
    read(&format!("{}/summary?{query}", base(id))).await
}

/// Every matching record as JSON lines, in the view's order.
pub fn export_url(id: &str, filters: &LogFilters) -> String {
    format!("{}/export?{}", base(id), filters.api_query())
}

/// The live tail of records after `after`, filtered like the view.
pub fn stream_url(id: &str, filters: &LogFilters, after: Option<u64>) -> String {
    let cursor = after.map(|seq| format!("&after={seq}")).unwrap_or_default();
    format!("{}/stream?{}{cursor}", base(id), filters.api_query())
}

pub async fn clear(id: &str, csrf: &str) -> Result<(), String> {
    request("POST", &format!("{}/clear", base(id)), None, csrf)
        .await
        .map(|_| ())
}
