use crate::{
    catalog_model,
    catalog_table::EgressRows,
    drawer::Drawer,
    pages::{PolicyPage, ProxyCreatePage, ProxyEditPage},
    policy_page::PolicyEditor,
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Empty, Notice, Pager, use_pagination};
use firemage_webui_component_layout::{
    CatalogHeading, CatalogLayout, CatalogNote, CatalogSearch, CatalogTab, CatalogTabs,
    is_search_match,
};
use firemage_webui_provider_api::{get, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

pub fn navigate(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(&format!("egress/{path}"));
    }
}

/// `#egress/{policies|proxies}/new` and `/{id}/edit` open full pages, as does
/// `policies/{id}/duplicate`; the catalogs render otherwise.
#[component]
pub fn EgressCatalog() -> Element {
    let route = firemage_webui_routes::use_egress_path();
    let path = route();
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    match segments.as_slice() {
        ["policies", "new"] => {
            return rsx! { PolicyEditor { onclose: |_| navigate("policies"), onsaved: |value: Value| navigate(&format!("policies/{}",text(&value,"id"))) } };
        }
        ["policies", id, action @ ("edit" | "duplicate")] => {
            let duplicate = *action == "duplicate";
            return rsx! { for id in [id] { PolicyPage { key: "{id}-{duplicate}", id: id.to_string(), duplicate } } };
        }
        ["proxies", "new"] => return rsx! { ProxyCreatePage {} },
        ["proxies", id, "edit"] => {
            return rsx! { for id in [id] { ProxyEditPage { key: "{id}", id: id.to_string() } } };
        }
        _ => {}
    }
    let proxies = segments.first() == Some(&"proxies");
    let selected = segments.get(1).copied().unwrap_or_default().to_owned();
    // Dioxus applies keys to iterator children, so changing catalogs drops pending requests and local state.
    rsx! { for proxies in [proxies] { Inventory { key: "{proxies}", proxies, selected: selected.clone() } } }
}

/// One catalog tab. The other catalog is fetched too: it gives the tab count and, for
/// policies, the alias of each row's upstream proxy.
#[component]
fn Inventory(proxies: bool, selected: String) -> Element {
    let auth = use_auth();
    let kind = if proxies { "proxies" } else { "policies" };
    let other_kind = if proxies { "policies" } else { "proxies" };
    let mut rows = use_resource(move || async move { get(&format!("/v1/egress/{kind}")).await });
    let mut other =
        use_resource(move || async move { get(&format!("/v1/egress/{other_kind}")).await });
    let search = use_signal(String::new);
    let pagination = use_pagination(search());
    let mut refresh = use_signal(|| 0u32);
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !rows.pending() {
                rows.restart();
            }
            if !other.pending() {
                other.restart();
            }
        }
    });
    let loaded = |resource: &Resource<Result<Value, String>>| {
        resource
            .read()
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map(catalog_model::rows)
    };
    let other_rows = loaded(&other);
    let (policy_count, proxy_count) = if proxies {
        (
            other_rows.as_ref().map(Vec::len),
            loaded(&rows).map(|r| r.len()),
        )
    } else {
        (
            loaded(&rows).map(|r| r.len()),
            other_rows.as_ref().map(Vec::len),
        )
    };
    let mut restart = move || {
        rows.restart();
        other.restart();
        refresh += 1;
    };
    let drawer = rsx! {
        for id in [selected.clone()].into_iter().filter(|id| !id.is_empty()) {
            Drawer { key: "{kind}-{id}-{refresh}", kind, id,
                onclose: move |_| navigate(kind),
                onedit: move |value: Value| navigate(&format!("{kind}/{}/edit",text(&value,"id"))),
                onchanged: move |_| restart(),
            }
        }
    };
    rsx! {
        style { {include_str!("catalog.css")} }
        section { class: "catalog-page",
            CatalogHeading { eyebrow: "CONNECTIVITY", title: "Egress", refresh_label: "Refresh egress",
                onrefresh: move |_| restart(),
                create_label: if proxies { "Create upstream proxy" } else { "Create policy" },
                oncreate: if auth.is_admin() {
                    Some(EventHandler::new(move |_| navigate(&format!("{kind}/new"))))
                } else { None },
            }
            CatalogTabs { onselect: |path: &str| navigate(path), tabs: vec![
                CatalogTab { label: "Egress policies", path: "policies", count: policy_count, active: !proxies },
                CatalogTab { label: "Upstream proxies", path: "proxies", count: proxy_count, active: proxies },
            ] }
            CatalogSearch { id: "egress-search", placeholder: if proxies { "Search upstream proxies" } else { "Search policies" }, label: "Search egress", value: search }
            CatalogLayout { open: !selected.is_empty(), drawer,
                match rows.read().as_ref() {
                    Some(Ok(value)) => {
                        let all = catalog_model::rows(value);
                        let filtered: Vec<Value> = all.iter().filter(|v| is_search_match(&search(), &text(v,"alias"))).cloned().collect();
                        rsx! {
                            if all.is_empty() { Empty { title: if proxies { "No upstream proxies" } else { "No egress policies" }, description: if proxies { "Create a proxy to share its route and credentials across policies." } else { "Create a policy, then select it when creating or editing a VM." } } }
                            else {
                                EgressRows { proxies, rows: pagination.slice(&filtered).to_vec(), selected: selected.clone(), upstreams: other_rows.clone().unwrap_or_default() }
                                Pager { pagination, total: filtered.len(), resource_total: all.len(), label: "Egress pages" }
                                CatalogNote { text: "Shared edits apply to every associated VM, including running VMs." }
                            }
                        }
                    },
                    Some(Err(error)) => rsx! { Notice { message: error.clone() } },
                    None => rsx! { p { "Loading egress…" } },
                }
            }
        }
    }
}
