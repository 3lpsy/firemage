use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, get, text};
use firemage_webui_routes::NetworkTab;
use serde_json::Value;

/// `run` scopes a Job's tab to one run; `live` keeps the 2 s poll going; `tools` (a Job's run
/// picker) ends the filter row. Keyed so a run or sub tab change discards filters, paging and
/// pending requests.
#[component]
pub fn Network(
    vm: Value,
    #[props(default)] run: Option<String>,
    #[props(default)] tab: NetworkTab,
    #[props(default = true)] live: bool,
    #[props(default)] tools: Option<Element>,
    onchanged: EventHandler<()>,
) -> Element {
    let id = text(&vm, "id");
    rsx! {
        style { {include_str!("style.css")} }
        for id in [id] {
            Panel { key: "network-{id}-{run:?}-{tab:?}", id, vm: vm.clone(), run: run.clone(), tab, live, tools: tools.clone(), onchanged }
        }
    }
}

#[component]
fn Panel(
    id: String,
    vm: Value,
    run: Option<String>,
    tab: NetworkTab,
    live: bool,
    tools: Option<Element>,
    onchanged: EventHandler<()>,
) -> Element {
    let filters = use_signal(crate::query::Filters::default);
    let mut refresh = use_signal(|| 0u32);
    // Live polling refreshes events every 2 s and the full-scope summary every fifth tick.
    let mut tick = use_signal(|| 0u32);
    let slow_tick = use_memo(move || tick() / 5);
    let pagination =
        firemage_webui_component_controls::use_cursor_pagination(format!("{id}/{run:?}/{tab:?}"));
    let mut cached = use_signal(|| None::<(String, Value)>);
    let base = format!("/v1/vms/{}/network", encode(&id));
    let page_query = crate::query::query(
        tab,
        run.as_deref(),
        &filters(),
        pagination.before(),
        Some(pagination.size() as u32),
    );
    let list = use_resource(use_reactive((&page_query,), {
        let base = base.clone();
        move |(query,)| {
            let _ = (refresh(), tick());
            let path = format!("{base}?{query}");
            async move { (query, get(&path).await) }
        }
    }));
    let summary = use_resource({
        let base = base.clone();
        let run = run.clone();
        move || {
            let _ = (refresh(), slow_tick());
            let path = format!(
                "{base}/summary{}",
                crate::query::summary_query(run.as_deref())
            );
            async move { get(&path).await }
        }
    });
    use_future(move || async move {
        if !live {
            return;
        }
        loop {
            gloo_timers::future::TimeoutFuture::new(2000).await;
            if !list.pending() && !summary.pending() {
                tick += 1;
            }
        }
    });
    use_effect(move || {
        if let Some((query, Ok(value))) = list.read().as_ref() {
            cached.set(Some((query.clone(), value.clone())));
        }
    });
    let first = cached()
        .filter(|(query, _)| query == &page_query)
        .map(|(_, value)| value);
    let error = list
        .read()
        .as_ref()
        .filter(|(query, _)| query == &page_query)
        .and_then(|(_, result)| result.as_ref().err())
        .cloned();
    let events = first
        .as_ref()
        .and_then(|v| v["events"].as_array())
        .cloned()
        .unwrap_or_default();
    let next = first.as_ref().and_then(|v| v["next_before"].as_i64());
    let totals = summary
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let export_query = crate::query::query(tab, run.as_deref(), &filters(), None, None);
    let reset = move |_| {
        pagination.reset();
        cached.set(None);
        refresh += 1;
    };
    rsx! {
        if run.is_none() || live {
            crate::monitoring::Monitoring { vm, summary: totals.clone(), onchanged: move |_| { refresh += 1; onchanged.call(()); } }
        }
        div { class: "heading compact vm-tab-heading",
            h3 { "{tab_title(tab)}" }
            crate::actions::Actions { id: id.clone(), run: run.clone(), export_query, pcap: totals["pcap_bytes"].as_u64().unwrap_or(0) > 0,
                oncleared: move |_| { pagination.reset(); cached.set(None); refresh += 1; onchanged.call(()); } }
        }
        if let Some(message) = error.clone() { Notice { message } }
        crate::summary::Strip { summary: totals.clone() }
        crate::filters::FilterRow { filters, http: tab == NetworkTab::Proxy, tools, onchange: reset }
        if first.is_some() {
            if events.is_empty() { crate::summary::EmptyState { tab, summary: totals.clone() } }
            else {
                crate::table::Table { tab, events: events.clone() }
            }
        } else if error.is_none() { p { role: "status", class: "muted", "Loading network events…" } }
        firemage_webui_component_controls::CursorPager { pagination, count: events.len(), next, busy: list.pending(), resource_total: first.as_ref().and_then(|value|value["resource_total"].as_u64()) }
    }
}

fn tab_title(tab: NetworkTab) -> &'static str {
    match tab {
        NetworkTab::Flows => "Flows",
        NetworkTab::Proxy => "HTTP traffic",
        NetworkTab::Tunnels => "Tunnel sessions",
        NetworkTab::Dns => "DNS queries",
        NetworkTab::Service => "Service traffic",
    }
}
