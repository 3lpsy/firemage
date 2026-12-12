use dioxus::prelude::*;
use firemage_webui_component_controls::Confirm;
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;
use serde_json::json;

/// Confirms and posts one bulk delete; the server validates every id before removing any.
#[component]
pub fn DeleteRuns(
    id: String,
    ids: Vec<String>,
    onclose: EventHandler<()>,
    ondone: EventHandler<Result<(), String>>,
) -> Element {
    let auth = use_auth();
    let count = ids.len();
    rsx! {
        Confirm {
            title: if count == 1 { "Delete run?".to_owned() } else { format!("Delete {count} runs?") },
            description: "This removes the selected runs' disks, serial output and Firecracker logs. The VM definition and its base disk are kept.",
            label: if count == 1 { "Delete run".to_owned() } else { format!("Delete {count} runs") },
            onclose,
            onconfirm: move |_| {
                let path = format!("/v1/vms/{}/runs/delete", encode(&id));
                let ids = ids.clone();
                spawn(async move {
                    let result = request("POST", &path, Some(json!({"ids": ids})), &auth.csrf()).await;
                    ondone.call(result.map(|_| ()));
                });
            },
        }
    }
}
