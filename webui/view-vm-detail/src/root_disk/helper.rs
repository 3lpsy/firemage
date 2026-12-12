use dioxus::prelude::*;
use firemage_webui_component_controls::{
    Modal, Notice, SectionHeading, is_vm_shutting_down, is_vm_stopped,
};
use firemage_webui_provider_api::{encode, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub(super) fn GuestHelper(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut confirming = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let job = vm["spec"]["kind"] == "job";
    let enabled = serde_json::from_value::<firemage_wire::VmSpec>(vm["spec"].clone())
        .is_ok_and(|spec| spec.is_guest_agent_injected());
    let running = vm["state"] == "running";
    let active = super::form::is_maintenance_active(&vm);
    let available = auth.is_admin()
        && !active
        && !is_vm_shutting_down(&vm)
        && (is_vm_stopped(&vm) || (running && !job));
    let label = if job {
        "Start next run"
    } else if running {
        "Shut down & start"
    } else {
        "Start VM"
    };
    let action = EventHandler::new(move |_: ()| {
        if !available || busy() {
            return;
        }
        let path = format!("/v1/vms/{}/actions", encode(&text(&vm, "id")));
        let body = json!({"action":if running { "restart" } else { "start" }});
        busy.set(true);
        error.set(String::new());
        spawn(async move {
            if let Err(message) = request("POST", &path, Some(body), &auth.csrf()).await {
                error.set(message);
            }
            busy.set(false);
            confirming.set(false);
            onchanged.call(());
        });
    });
    rsx! {
        section { class: "root-guest-helper",
            SectionHeading { title: "Guest helper" }
            div { class: "root-helper-row",
                div {
                    p { class: "small", if !enabled { "The resident guest agent is disabled. Boot setup uses the bundled helper when needed." } else if job { "Each new run loads this host's current helper." } else { "The next cold start loads this host's current helper." } }
                    p { class: "small muted", if !enabled { "Enable Guest agent in Configure when this VM needs a resident helper." } else if job { "Refresh the base only when you also want a new OCI image." } else { "A helper update keeps the root disk. Older guest init may still require a rebuild." } }
                }
                if auth.is_admin() && enabled {
                    button { disabled: !available || busy(), onclick: move |_| if running { confirming.set(true); } else { action.call(()); }, "{label}" }
                }
            }
            Notice { message: error() }
        }
        if confirming() {
            Modal { title: "Shut down & start VM", onclose: move |_| confirming.set(false),
                if busy() {
                    p { role: "status", "Waiting for shutdown, then starting with the current guest helper…" }
                    p { class: "small muted", "You can close this view. An accepted restart continues on the server. Force Stop cancels the restart." }
                    div { class: "actions end", button { onclick: move |_| confirming.set(false), "Close" } }
                } else {
                    p { "Stop the workload, then cold start with this host's current guest helper." }
                    p { "The root disk, volumes and OCI image are kept. Terminal sessions close." }
                    div { class: "actions end",
                        button { onclick: move |_| confirming.set(false), "Cancel" }
                        button { class: "primary", onclick: move |_| action.call(()), "Shut down & start" }
                    }
                }
            }
        }
    }
}
