use dioxus::prelude::*;
use firemage_mount_types::MountAttachmentStatus;
use firemage_webui_provider_api::{encode, request};
use firemage_webui_provider_auth::use_auth;

#[component]
pub fn RetryMount(
    vm_id: String,
    mount_id: String,
    #[props(default)] binding: Option<MountAttachmentStatus>,
    #[props(default)] disabled: bool,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut busy = use_signal(|| false);
    let mut accepted = use_signal(|| false);
    let mut error = use_signal(String::new);
    rsx! {
        if auth.is_admin() {
            div { class: "mount-retry actions",
                button { r#type: "button", disabled: disabled || busy(), onclick: move |_| {
                    busy.set(true); accepted.set(false); error.set(String::new());
                    let path = format!("/v1/vms/{}/mounts/{}/retry", encode(&vm_id), encode(&mount_id));
                    let body = serde_json::json!({ "run_token": binding.as_ref().map(|binding| &binding.run_token), "binding_generation": binding.as_ref().map(|binding| binding.binding_generation) });
                    spawn(async move {
                        match request("POST", &path, Some(body), &auth.csrf()).await {
                            Ok(_) => { accepted.set(true); onchanged.call(()); }, Err(message) => error.set(message),
                        }
                        busy.set(false);
                    });
                }, if busy() { "Retrying…" } else { "Retry sync" } }
                if accepted() { span { role: "status", "Retry requested" } }
                if !error().is_empty() { span { role: "alert", "{error}" } }
            }
        }
    }
}
