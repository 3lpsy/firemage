use dioxus::prelude::*;
use firemage_webui_component_controls::Confirm;
use firemage_webui_provider_api::{encode, request};

/// Hangs up a named session after the standard confirmation; `main` and ephemeral shells have
/// no Kill.
#[component]
pub fn Kill(
    vm: String,
    name: String,
    csrf: String,
    onkilled: EventHandler<()>,
    onerror: EventHandler<String>,
) -> Element {
    let mut confirming = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let path = format!("/v1/vms/{}/shell/sessions/{}", encode(&vm), encode(&name));
    rsx! {
        button { r#type: "button", class: "danger", disabled: busy(),
            title: "Kill session {name}", onclick: move |_| confirming.set(true), "Kill" }
        if confirming() {
            Confirm {
                title: "Kill session {name}?",
                description: format!("Hangs up session {name}, then kills whatever is left of it 5 s later. Its output and exit status are lost."),
                label: "Kill session",
                onclose: move |_| confirming.set(false),
                onconfirm: move |_| {
                    confirming.set(false);
                    busy.set(true);
                    let (path, csrf) = (path.clone(), csrf.clone());
                    spawn(async move {
                        match request("DELETE", &path, None, &csrf).await {
                            Ok(_) => onkilled.call(()),
                            Err(error) => onerror.call(error),
                        }
                        busy.set(false);
                    });
                },
            }
        }
    }
}
