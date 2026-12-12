use crate::{Page, normalize_path, split_route_query};
use dioxus::prelude::*;

fn active_route_string() -> String {
    dioxus::prelude::try_consume_context::<dioxus::router::RouterContext>()
        .or_else(dioxus::router::root_router)
        .map(|router| router.full_route_string())
        .unwrap_or_else(crate::query::current_location)
}

fn current_page_from(route: &str) -> Page {
    Page::from_slug(split_route_query(route).0)
}

fn strip_route_prefix(route: &str, prefix: &str) -> String {
    let normalized = normalize_path(route);
    if prefix == "/" {
        return normalized.trim_start_matches('/').to_owned();
    }
    normalized
        .strip_prefix(prefix)
        .map(str::to_owned)
        .unwrap_or_default()
}

pub(crate) fn push_path(path: &str) {
    let target = normalize_path(path);
    if let Some(router) = dioxus::prelude::try_consume_context::<dioxus::router::RouterContext>()
        .or_else(dioxus::router::root_router)
    {
        router.push(dioxus::router::NavigationTarget::Internal(target));
        return;
    }
    if let Some(history) = web_sys::window().and_then(|window| window.history().ok()) {
        let _ = history.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&target));
    }
}

fn replace_in_place(path: &str) {
    let target = normalize_path(path);
    if let Some(history) = web_sys::window().and_then(|window| window.history().ok()) {
        let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&target));
    }
}

/// Top-level page synced with Dioxus `WebHistory` routing.
pub fn use_page() -> Signal<Page> {
    let route = active_route_string();
    let mut last_route = use_hook(|| CopyValue::new(route.clone()));
    let mut page = use_signal(|| current_page_from(&route));
    if *last_route.read() != route && !crate::leave::is_route_change_blocked() {
        last_route.set(route.clone());
        let next = current_page_from(&route);
        if *page.peek() != next {
            page.set(next);
        }
    }
    use_effect(move || {
        let selected = page();
        if current_page_from(&crate::query::current_location()) != selected {
            navigate(selected);
        }
    });
    page
}

pub fn navigate(page: Page) {
    push_path(page.slug());
}

/// Pushes an arbitrary internal path (with or without leading `/`) onto the router history.
pub fn navigate_path(path: &str) {
    push_path(path);
}

pub fn use_vm_id() -> Signal<String> {
    use_path("/vms/")
}

pub fn use_egress_path() -> Signal<String> {
    use_path("/egress/")
}

/// `/secrets/{secrets|providers}[/{name or id}]`; bare `/secrets` opens the Secrets tab.
pub fn use_secrets_path() -> Signal<String> {
    use_path("/secrets/")
}

pub fn navigate_secrets(path: &str) {
    navigate_credentials(path);
}

/// Raw path includes legacy `/secrets` routes so old detail links remain addressable.
pub fn use_credentials_path() -> Signal<String> {
    use_path("/")
}

pub fn navigate_credentials(path: &str) {
    push_path(&format!("/credentials/{}", path.trim_start_matches('/')));
}

pub fn ensure_canonical_credentials(path: &crate::CredentialsPath) {
    let canonical = path.path();
    let current = format!("/{}", crate::route_path());
    if current != canonical {
        replace_in_place(&canonical);
    }
}

pub fn use_hardware_path() -> Signal<String> {
    use_path("/hardware/")
}

pub fn navigate_hardware(path: &str) {
    push_path(&format!("/hardware/{}", path.trim_start_matches('/')));
}

pub fn use_snapshot_id() -> Signal<String> {
    use_path("/snapshots/")
}

pub fn use_mount_path() -> Signal<String> {
    use_path("/mounts/")
}

pub fn navigate_mount_editor(id: Option<&str>) {
    let path = id.map_or_else(|| "/mounts/new".into(), |id| format!("/mounts/{id}/edit"));
    push_path(&path);
}

/// `/assets/{id}` opens one asset's page; bare `/assets` opens the library.
pub fn use_asset_path() -> Signal<String> {
    use_path("/assets/")
}

pub fn navigate_asset(id: &str) {
    push_path(&format!("/assets/{id}"));
}

/// `/services/new` and `/services/{id}/edit`; bare `/services` opens the catalog.
pub fn use_service_path() -> Signal<String> {
    use_path("/services/")
}

pub fn navigate_service_editor(id: Option<&str>) {
    let path = id.map_or_else(
        || "/services/new".into(),
        |id| format!("/services/{id}/edit"),
    );
    push_path(&path);
}

fn use_path(prefix: &'static str) -> Signal<String> {
    let route = active_route_string();
    let mut last_route = use_hook(|| CopyValue::new(route.clone()));
    let mut id = use_signal(|| strip_route_prefix(&route, prefix));
    if *last_route.read() != route && !crate::leave::is_route_change_blocked() {
        last_route.set(route.clone());
        let next = strip_route_prefix(&route, prefix);
        if *id.peek() != next {
            id.set(next);
        }
    }
    id
}

pub fn navigate_vm(id: &str) {
    push_path(&format!("/vms/{id}/overview"));
}

pub fn navigate_vm_editor(id: Option<&str>) {
    let path = id.map_or_else(|| "/vms/new".into(), |id| format!("/vms/{id}/edit"));
    push_path(&path);
}

pub fn navigate_vm_tab(id: &str, tab: crate::VmTab, run: Option<&str>) {
    push_path(&format!("/{}", crate::vm_tab_path(id, tab, run)));
}

/// Rewrites pre-grouping tab slugs in place so history keeps one canonical URL per tab.
pub fn ensure_canonical_vm_tab(id: &str, tab: crate::VmTab, run: Option<&str>) {
    let canonical = crate::vm_tab_path(id, tab, run);
    if crate::route_path() != canonical {
        let query = crate::route_query();
        let suffix = if query.is_empty() {
            String::new()
        } else {
            format!("?{query}")
        };
        replace_in_place(&format!("/{canonical}{suffix}"));
    }
}
