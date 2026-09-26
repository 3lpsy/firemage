use dioxus::prelude::*;
use firemage_webui_component_controls::{CopyButton, CopySource, Icon};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/shell.js")]
extern "C" {
    #[wasm_bindgen(js_name = mountShell)]
    fn mount_shell(container: &str, status: &str, action: &str, id: &str, csrf: &str) -> JsValue;
    #[wasm_bindgen(js_name = disposeShell)]
    fn dispose_shell(handle: &JsValue);
}

#[component]
pub fn Session(id: String, csrf: String) -> Element {
    let handle = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None::<JsValue>)));
    let cleanup = handle.clone();
    use_drop(move || {
        if let Some(value) = cleanup.borrow_mut().take() {
            dispose_shell(&value);
        }
    });
    let container = format!("shell-{id}");
    let status = format!("shell-status-{id}");
    let action = format!("shell-action-{id}");
    let mount_container = container.clone();
    let mount_status = status.clone();
    let mount_action = action.clone();
    rsx! {
        crate::header::Header { actions: rsx! {
            div { class: "actions shell-actions",
                span { id: status, class: "shell-status", role: "status", "Connecting…" }
                CopyButton { source: CopySource::Terminal(container.clone()), label: "Copy Web Shell output" }
                button { id: action, class: "icon-button", r#type: "button",
                    title: "Disconnect Web Shell", "aria-label": "Disconnect Web Shell",
                    span { "data-connection-icon": "connect", hidden: true, Icon { name: "plug", size: 16 } }
                    span { "data-connection-icon": "disconnect", Icon { name: "unplug", size: 16 } }
                }
            }
        } }
        div { id: container, class: "web-shell-terminal", onmounted: move |_| {
            *handle.borrow_mut() = Some(mount_shell(&mount_container, &mount_status, &mount_action, &id, &csrf));
        } }
    }
}
