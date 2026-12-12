use dioxus::prelude::*;
use serde_json::Value;

#[component]
pub fn Subeditors(
    kind: String,
    spec: Value,
    mut vm: Value,
    onclose: EventHandler<()>,
    onapply: EventHandler<Value>,
) -> Element {
    let auth = firemage_webui_provider_auth::use_auth();
    let owner = vm["owner_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| firemage_webui_provider_api::text(&auth.session.read()["user"], "id"));
    vm["spec"] = spec;
    match kind.as_str() {
        "environment" => {
            rsx! { firemage_webui_component_environment::EnvironmentEditor { vm, onclose, onapply, onsaved: |_| {} } }
        }
        "security" => {
            rsx! { firemage_webui_component_security::LimitsEditor { vm, onclose, onapply, onsaved: |_| {} } }
        }
        "boot" => {
            rsx! { firemage_webui_component_boot::BootEditor { vm, onclose, onapply, onsaved: |_| {} } }
        }
        "storage" => {
            rsx! { crate::extra_editor::StorageEditor { spec: vm["spec"].clone(), owner, onclose, onapply } }
        }
        _ => rsx! {},
    }
}
