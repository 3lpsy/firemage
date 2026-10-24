//! Optional host device inventory and administrator enrollment.
mod device;
mod inventory;
mod observations;
use dioxus::prelude::*;
use firemage_hardware_types::HardwareMethod;
use firemage_webui_component_controls::Notice;
use firemage_webui_view_hardware::{GrantEditor, STYLE, labels};
use uuid::Uuid;

#[component]
pub fn Hardware() -> Element {
    let path = firemage_webui_routes::use_hardware_path();
    let path = path();
    let segments: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let content = match segments.as_slice() {
        ["devices", id] => id.parse::<Uuid>().ok().map(|id| rsx! { device::DevicePage { key: "{id}", id } }),
        ["grants", "new"] => Some(rsx! { GrantEditor {} }),
        ["grants", "new", "vm", id] => id.parse::<Uuid>().ok().map(|id| rsx! { GrantEditor { key: "{id}", vm_id: Some(id) } }),
        ["grants", "new", "device", id] => id.parse::<Uuid>().ok().map(|id| rsx! { GrantEditor { key: "{id}", device_id: Some(id) } }),
        ["grants", vm, grant] => vm.parse::<Uuid>().ok().zip(grant.parse::<Uuid>().ok())
            .map(|(vm, grant)| rsx! { GrantEditor { key: "{vm}-{grant}", vm_id: Some(vm), grant_id: Some(grant) } }),
        [] => Some(rsx! { inventory::Inventory { method: HardwareMethod::ALL[0] } }),
        [slug] => Some(rsx! { inventory::Inventory { method: labels::method_tab(slug) } }),
        _ => None,
    };
    rsx! { style { {STYLE} }
        if let Some(content) = content { {content} }
        else { Notice { message: "Hardware page not found." } a { class: "button", href: "#hardware", "Hardware" } }
    }
}
