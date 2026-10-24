//! VM inventory, live resource totals, creation, and selected VM details.
mod inventory;
mod page;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{encode, get};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_view_vm_detail::VmDetail;
#[component]
pub fn Vms() -> Element {
    let vm_id = firemage_webui_routes::use_vm_id();
    match firemage_webui_routes::parse_vm_path(&vm_id()) {
        firemage_webui_routes::VmPath::Create => rsx! { page::CreateVmPage {} },
        firemage_webui_routes::VmPath::Edit(id) => {
            rsx! { for id in [id] { page::EditVmPage { key: "{id}", id: id.clone() } } }
        }
        firemage_webui_routes::VmPath::Detail { id, tab, run } => {
            firemage_webui_routes::ensure_canonical_vm_tab(&id, tab, run.as_deref());
            rsx! { for id in [id] { page::VmPage { key: "{id}-{run:?}", id: id.clone(), tab, run: run.clone() } } }
        }
        firemage_webui_routes::VmPath::Inventory => rsx! { Inventory {} },
        // The app shell renders the full-screen shell before this page.
        firemage_webui_routes::VmPath::Shell { .. } => rsx! {},
    }
}

#[component]
fn Inventory() -> Element {
    let auth = use_auth();
    let mut refresh = use_signal(|| 0u32);
    let mut importing = use_signal(|| false);
    let mut selected = use_signal(String::new);
    let mut filter = use_signal(String::new);
    let mut state_filter = use_signal(String::new);
    let mut kind_filter = use_signal(String::new);
    let pagination = use_pagination(format!("{}|{}|{}", filter(), state_filter(), kind_filter()));
    let rows = use_resource(move || {
        let _ = refresh();
        let page = *pagination.state.read();
        let path = format!(
            "/v1/vms/page?page={}&per_page={}&search={}&state={}&kind={}",
            page.page,
            page.size,
            encode(&filter()),
            encode(&state_filter()),
            encode(&kind_filter())
        );
        async move { get(&path).await.map(|value| (path, value)) }
    });
    let mut chosen_cache = use_signal(|| None::<serde_json::Value>);
    let chosen_resource = use_resource(move || {
        let _ = refresh();
        let id = selected();
        async move {
            if id.is_empty() {
                Ok(None)
            } else {
                get(&format!("/v1/vms/{}", encode(&id))).await.map(Some)
            }
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !rows.pending() && !chosen_resource.pending() {
                refresh += 1;
            }
        }
    });
    let mut cached = use_signal(|| None::<(String, serde_json::Value)>);
    use_effect(move || {
        if let Some(Ok(value)) = rows.read().as_ref() {
            cached.set(Some(value.clone()));
        }
    });
    let page = *pagination.state.read();
    let current_path = format!(
        "/v1/vms/page?page={}&per_page={}&search={}&state={}&kind={}",
        page.page,
        page.size,
        encode(&filter()),
        encode(&state_filter()),
        encode(&kind_filter())
    );
    let result = cached
        .read()
        .as_ref()
        .filter(|(path, _)| path == &current_path)
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    let list = result["items"].as_array().cloned().unwrap_or_default();
    let total = result["total"].as_u64().unwrap_or_default() as usize;
    let resource_total = result["resource_total"].as_u64().unwrap_or_default() as usize;
    let (inventory_total, summary) = cached
        .read()
        .as_ref()
        .map(|(_, value)| {
            (
                value["resource_total"].as_u64().unwrap_or_default(),
                value["summary"].clone(),
            )
        })
        .unwrap_or_default();
    let running = summary["running"].as_u64().unwrap_or_default();
    let cpus = summary["vcpus"].as_u64().unwrap_or_default();
    let memory = summary["memory_mib"].as_u64().unwrap_or_default();
    use_effect(move || {
        if let Some(Ok(value)) = chosen_resource.read().as_ref() {
            chosen_cache.set(value.clone());
        }
    });
    let chosen = chosen_cache().filter(|value| value["id"].as_str() == Some(selected().as_str()));
    rsx! {
        div { class: "heading",
            div {
                div { class: "eyebrow", "COMPUTE" }
                h1 { "Virtual machines" }
            }
            if auth.is_admin() {
                div { class: "actions", button { onclick: move |_| importing.set(true), Icon { name: "import", size: 16 } "Import" } button { class: "primary", onclick: move |_| firemage_webui_routes::navigate_vm_editor(None), "+ Create VM" } }
            }
        }
        div { class: "metrics",
            Metric {
                label: "Running",
                value: running.to_string(),
                unit: format!("/ {inventory_total}"),
            }
            Metric { label: "Configured vCPUs", value: cpus.to_string() }
            Metric {
                label: "Configured memory",
                value: format!("{:.1}", memory as f64 / 1024.),
                unit: "GiB",
            }
            div { class: "metric live-metric",
                span { "Inventory" }
                strong {
                    span { class: "live-dot" }
                    "Live"
                }
                small { "Refreshes every 5 seconds" }
            }
        }
        if let Some(Err(error)) = rows.read().as_ref() {
            Notice { message: error.clone() }
        }
        div { class: if chosen.is_some() { "workspace with-detail" } else { "workspace" },
            section { class: "inventory",
                div { class: "toolbar",
                    input {
                        id: "vm-search",
                        r#type: "search",
                        "aria-label": "Filter virtual machines",
                        placeholder: "Filter by name…",
                        value: "{filter}",
                        oninput: move |e| filter.set(e.value()),
                    }
                    select {
                        "aria-label": "Filter by type",
                        value: "{kind_filter}",
                        onchange: move |e| kind_filter.set(e.value()),
                        option { value: "", selected: kind_filter().is_empty(), "All types" }
                        option { value: "persistent", selected: kind_filter() == "persistent", "Persistent" }
                        option { value: "job", selected: kind_filter() == "job", "Job" }
                    }
                    select {
                        "aria-label": "Filter by state",
                        value: "{state_filter}",
                        onchange: move |e| state_filter.set(e.value()),
                        option { value: "", selected: state_filter().is_empty(), "All states" }
                        for state in ["defined", "ready", "starting", "running", "stopping", "paused", "stopped", "failed", "unknown"] {
                            option { value: state, selected: state_filter() == state, "{state}" }
                        }
                    }
                    button {
                        "aria-label": "Refresh virtual machines",
                        onclick: move |_| refresh += 1,
                        Icon { name: "refresh" }
                    }
                }
                if result.is_null() { p { role: "status", "Loading virtual machines…" } } else if resource_total == 0 {
                    Empty {
                        title: "No virtual machines yet",
                        description: if auth.is_admin() { "Create a VM from an OCI image, a local disk, or verified remote assets." } else { "Your virtual machines will appear here." },
                    }
                } else {
                    inventory::VmTable { rows: list, selected, has_detail: chosen.is_some() }
                    Pager { pagination, total, resource_total, busy: rows.pending(), label: "Virtual machine pages" }
                }
            }
            if let Some(Err(error)) = chosen_resource.read().as_ref() {
                Notice { message: error.clone() }
            }
            for vm in chosen.clone() {
                VmDetail {
                    key: r#"{vm["id"].as_str().unwrap_or_default()}"#,
                    vm,
                    onchanged: move | _ | refresh
                                                += 1,
                    onclose: move |_| selected.set(String::new()),
                }
            }
        }
        if importing() { firemage_webui_view_vm_transfer::ImportVm { onclose: move |_| importing.set(false), onsaved: move |id| { importing.set(false); selected.set(id); refresh += 1; } } }
    }
}
