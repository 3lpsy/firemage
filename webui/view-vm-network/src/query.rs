use firemage_webui_provider_api::encode;
use firemage_webui_routes::NetworkTab;

/// Filter row state; times are milliseconds since the epoch, already converted from the inputs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filters {
    pub verdict: String,
    pub protocol: String,
    pub q: String,
    pub port: String,
    pub since: Option<i64>,
    pub until: Option<i64>,
}

/// Event kinds each sub tab lists; Flows includes dropped packet buckets.
pub fn kinds(tab: NetworkTab) -> &'static str {
    match tab {
        NetworkTab::Flows => "flow,drop",
        NetworkTab::Proxy => "http",
        NetworkTab::Tunnels => "tunnel",
        NetworkTab::Dns => "dns",
        NetworkTab::Service => "",
    }
}

/// Query string (without `?`) for the list and export routes; `before` pages, `limit` caps.
pub fn query(
    tab: NetworkTab,
    run: Option<&str>,
    filters: &Filters,
    before: Option<i64>,
    limit: Option<u32>,
) -> String {
    let mut parts = vec![format!("kind={}", kinds(tab))];
    if let Some(run) = run.filter(|run| !run.is_empty()) {
        parts.push(format!("run={}", encode(run)));
    }
    if tab == NetworkTab::Proxy && matches!(filters.protocol.as_str(), "http" | "websocket") {
        parts.push(format!("protocol={}", filters.protocol));
    }
    if !filters.verdict.is_empty() {
        parts.push(format!("verdict={}", encode(&filters.verdict)));
    }
    let q = filters.q.trim();
    if !q.is_empty() {
        parts.push(format!("q={}", encode(q)));
    }
    if let Ok(port) = filters.port.trim().parse::<u16>() {
        parts.push(format!("port={port}"));
    }
    for (name, value) in [
        ("since", filters.since),
        ("until", filters.until),
        ("before", before),
    ] {
        if let Some(value) = value {
            parts.push(format!("{name}={value}"));
        }
    }
    if let Some(limit) = limit {
        parts.push(format!("limit={limit}"));
    }
    parts.join("&")
}

/// Query string of the summary route.
pub fn summary_query(run: Option<&str>) -> String {
    run.filter(|run| !run.is_empty())
        .map(|run| format!("?run={}", encode(run)))
        .unwrap_or_default()
}

/// Milliseconds since the epoch of a `datetime-local` input value, in the browser's zone.
pub fn datetime_ms(value: &str) -> Option<i64> {
    if value.is_empty() {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let time = js_sys::Date::new(&wasm_bindgen::JsValue::from_str(value)).get_time();
        (!time.is_nan()).then_some(time as i64)
    }
    #[cfg(not(target_arch = "wasm32"))]
    value.parse().ok()
}
