use crate::Page;
use dioxus::prelude::*;
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};

fn current_page() -> Page {
    web_sys::window()
        .and_then(|window| window.location().hash().ok())
        .map(|hash| Page::from_slug(hash.trim_start_matches('#')))
        .unwrap_or(Page::Vms)
}

/// URL fragments keep sidebar navigation addressable without server routes.
pub fn use_page() -> Signal<Page> {
    let mut page = use_signal(current_page);
    let listener = use_hook(move || {
        let listener = Rc::new(Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            if crate::leave::is_hash_change_blocked() {
                return;
            }
            let next = current_page();
            if page() != next {
                page.set(next);
            }
        }));
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "hashchange",
                listener.as_ref().as_ref().unchecked_ref(),
            );
        }
        listener
    });
    use_drop(move || {
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback(
                "hashchange",
                listener.as_ref().as_ref().unchecked_ref(),
            );
        }
    });
    use_effect(move || {
        let selected = page();
        if current_page() != selected {
            navigate(selected);
        }
    });
    page
}

pub fn navigate(page: Page) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(page.slug());
    }
}

fn current_path(prefix: &str) -> String {
    web_sys::window()
        .and_then(|window| window.location().hash().ok())
        .and_then(|hash| hash.strip_prefix(prefix).map(str::to_owned))
        .unwrap_or_default()
}

pub fn use_vm_id() -> Signal<String> {
    use_path("#vms/")
}

pub fn use_egress_path() -> Signal<String> {
    use_path("#egress/")
}

/// `#secrets/{secrets|providers}[/{name or id}]`; bare `#secrets` opens the Secrets tab.
pub fn use_secrets_path() -> Signal<String> {
    use_path("#secrets/")
}

pub fn navigate_secrets(path: &str) {
    navigate_credentials(path);
}

/// Raw fragment includes legacy Secrets routes so old detail links remain addressable.
pub fn use_credentials_path() -> Signal<String> {
    use_path("#")
}

pub fn navigate_credentials(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(&format!("credentials/{path}"));
    }
}

pub fn ensure_canonical_credentials(path: &crate::CredentialsPath) {
    let canonical = path.fragment();
    if let Some(window) = web_sys::window()
        && window.location().hash().ok().as_deref() != Some(canonical.as_str())
    {
        let _ = window.location().replace(&canonical);
    }
}

pub fn use_hardware_path() -> Signal<String> {
    use_path("#hardware/")
}

pub fn navigate_hardware(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(&format!("hardware/{path}"));
    }
}

pub fn use_snapshot_id() -> Signal<String> {
    use_path("#snapshots/")
}

pub fn use_mount_path() -> Signal<String> {
    use_path("#mounts/")
}

pub fn navigate_mount_editor(id: Option<&str>) {
    if let Some(window) = web_sys::window() {
        let path = id.map_or_else(|| "mounts/new".into(), |id| format!("mounts/{id}/edit"));
        let _ = window.location().set_hash(&path);
    }
}

/// `#assets/{id}` opens one asset's page; bare `#assets` opens the library.
pub fn use_asset_path() -> Signal<String> {
    use_path("#assets/")
}

pub fn navigate_asset(id: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(&format!("assets/{id}"));
    }
}

/// `#services/new` and `#services/{id}/edit`; bare `#services` opens the catalog.
pub fn use_service_path() -> Signal<String> {
    use_path("#services/")
}

pub fn navigate_service_editor(id: Option<&str>) {
    if let Some(window) = web_sys::window() {
        let path = id.map_or_else(|| "services/new".into(), |id| format!("services/{id}/edit"));
        let _ = window.location().set_hash(&path);
    }
}

fn use_path(prefix: &'static str) -> Signal<String> {
    let mut id = use_signal(|| current_path(prefix));
    let listener = use_hook(move || {
        let listener = Rc::new(Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            if !crate::leave::is_hash_change_blocked() {
                id.set(current_path(prefix));
            }
        }));
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "hashchange",
                listener.as_ref().as_ref().unchecked_ref(),
            );
        }
        listener
    });
    use_drop(move || {
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback(
                "hashchange",
                listener.as_ref().as_ref().unchecked_ref(),
            );
        }
    });
    id
}

pub fn navigate_vm(id: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(&format!("vms/{id}/overview"));
    }
}

pub fn navigate_vm_editor(id: Option<&str>) {
    if let Some(window) = web_sys::window() {
        let path = id.map_or_else(|| "vms/new".into(), |id| format!("vms/{id}/edit"));
        let _ = window.location().set_hash(&path);
    }
}

pub fn navigate_vm_tab(id: &str, tab: crate::VmTab, run: Option<&str>) {
    if let Some(window) = web_sys::window() {
        let _ = window
            .location()
            .set_hash(&crate::vm_tab_path(id, tab, run));
    }
}

/// Rewrites pre-grouping tab slugs in place so history keeps one canonical URL per tab.
pub fn ensure_canonical_vm_tab(id: &str, tab: crate::VmTab, run: Option<&str>) {
    let canonical = crate::vm_tab_path(id, tab, run);
    if let Some(window) = web_sys::window()
        && window.location().hash().ok().as_deref() != Some(&format!("#{canonical}"))
    {
        let _ = window.location().replace(&format!("#{canonical}"));
    }
}
