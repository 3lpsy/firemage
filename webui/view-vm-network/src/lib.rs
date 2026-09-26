//! Network tab of the VM page: monitored flows, proxy requests, tunnels and DNS per VM or run.
mod actions;
mod filters;
mod markers;
mod query;
mod rows;
mod summary;
mod table;
#[cfg(test)]
mod tests;
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, get, text};
use firemage_webui_routes::NetworkTab;
use serde_json::Value;

/// `run` scopes a Job's tab to one run; `live` keeps the 2 s poll going. Keyed so a
/// run or sub tab change discards filters, paging and pending requests.
#[component]
pub fn Network(
    vm: Value,
    #[props(default)] run: Option<String>,
    #[props(default)] tab: NetworkTab,
    #[props(default = true)] live: bool,
    onchanged: EventHandler<()>,
) -> Element {
    let id = text(&vm, "id");
    rsx! {
        style { {include_str!("style.css")} }
        for id in [id] {
            Panel { key: "network-{id}-{run:?}-{tab:?}", id, run: run.clone(), tab, live, onchanged }
        }
    }
}

#[component]
fn Panel(
    id: String,
    run: Option<String>,
    tab: NetworkTab,
    live: bool,
    onchanged: EventHandler<()>,
) -> Element {
    let filters = use_signal(query::Filters::default);
    let mut refresh = use_signal(|| 0u32);
    // Pages fetched through Load more, appended after the first page. While any are loaded the
    // poll leaves the list alone (only the summary refreshes) so the page boundary stays put.
    let mut more = use_signal(Vec::<Value>::new);
    let mut list_refresh = use_signal(|| 0u32);
    // None until Load more ran; then the cursor the next page starts before, None when exhausted.
    let mut cursor = use_signal(|| None::<Option<i64>>);
    let mut loading_more = use_signal(|| false);
    let mut error = use_signal(String::new);
    let base = format!("/v1/vms/{}/network", encode(&id));
    let list = use_resource({
        let base = base.clone();
        let run = run.clone();
        move || {
            let _ = list_refresh();
            let path = format!(
                "{base}?{}",
                query::query(tab, run.as_deref(), &filters(), None, None)
            );
            async move { get(&path).await }
        }
    });
    let summary = use_resource({
        let base = base.clone();
        let run = run.clone();
        move || {
            let _ = refresh();
            let path = format!("{base}/summary{}", query::summary_query(run.as_deref()));
            async move { get(&path).await }
        }
    });
    use_future(move || async move {
        if !live {
            return;
        }
        loop {
            gloo_timers::future::TimeoutFuture::new(2000).await;
            refresh += 1;
            if more().is_empty() {
                list_refresh += 1;
            }
        }
    });
    let first = list.read().as_ref().and_then(|r| r.as_ref().ok()).cloned();
    let events: Vec<Value> = first
        .as_ref()
        .and_then(|v| v["events"].as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .chain(more())
        .collect();
    let next = match cursor() {
        Some(next) => next,
        None => first.as_ref().and_then(|v| v["next_before"].as_i64()),
    };
    let totals = summary
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let export_query = query::query(tab, run.as_deref(), &filters(), None, None);
    let more_path = format!(
        "{base}?{}",
        query::query(tab, run.as_deref(), &filters(), next, None)
    );
    let reset = move |_| {
        more.set(Vec::new());
        cursor.set(None);
        refresh += 1;
        list_refresh += 1;
    };
    rsx! {
        div { class: "heading compact vm-tab-heading",
            h3 { "{tab_title(tab)}" }
            actions::Actions { id: id.clone(), run: run.clone(), export_query, pcap: totals["pcap_bytes"].as_u64().unwrap_or(0) > 0,
                oncleared: move |_| { more.set(Vec::new()); cursor.set(None); refresh += 1; list_refresh += 1; onchanged.call(()); } }
        }
        Notice { message: error() }
        summary::Strip { summary: totals.clone() }
        filters::FilterRow { filters, onchange: reset }
        match list.read().as_ref() {
            Some(Ok(_)) if events.is_empty() => rsx! { summary::EmptyState { tab, summary: totals.clone() } },
            Some(Ok(_)) => rsx! {
                table::Table { tab, events: events.clone() }
                if next.is_some() {
                    div { class: "actions end net-more",
                        button { disabled: loading_more(), onclick: move |_| {
                            let path = more_path.clone();
                            loading_more.set(true);
                            spawn(async move {
                                match get(&path).await {
                                    Ok(page) => {
                                        more.write().extend(page["events"].as_array().cloned().unwrap_or_default());
                                        cursor.set(Some(page["next_before"].as_i64()));
                                    }
                                    Err(message) => error.set(message),
                                }
                                loading_more.set(false);
                            });
                        }, if loading_more() { "Loading…" } else { "Load more" } }
                    }
                }
            },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } },
            None => rsx! { p { role: "status", class: "muted", "Loading network events…" } },
        }
    }
}

fn tab_title(tab: NetworkTab) -> &'static str {
    match tab {
        NetworkTab::Flows => "Flows",
        NetworkTab::Proxy => "Proxy requests",
        NetworkTab::Tunnels => "Tunnel sessions",
        NetworkTab::Dns => "DNS queries",
    }
}
