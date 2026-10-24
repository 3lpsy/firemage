//! "Start with overrides" dialog for Job VMs: tabbed per-run userdata, environment, resource,
//! command, metadata and monitoring changes posted as `{"action":"start","overrides":{...}}`.
mod environment;
mod overrides;
mod tabs;
mod userdata;
use dioxus::prelude::*;
use firemage_webui_component_code::{CodeEditor, Syntax};
use firemage_webui_component_controls::{Editor, Field, Modal, Notice};
use firemage_webui_provider_api::{encode, request, text};
use firemage_webui_provider_auth::use_auth;
use overrides::{Baseline, Draft};
use serde_json::{Value, json};
use tabs::{Tab, TabBar};

#[component]
pub fn StartWithOverrides(
    vm: Value,
    onclose: EventHandler<()>,
    onstarted: EventHandler<()>,
    onstopped: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let baseline = use_hook(|| Baseline::of(&vm["spec"]));
    let command = use_signal(|| baseline.command.clone());
    let environment = use_signal(Vec::<(String, Value)>::new);
    let userdata = use_signal(|| baseline.userdata.clone());
    let metadata = use_signal(|| baseline.metadata.clone());
    let vcpus = use_signal(|| baseline.vcpus.clone());
    let memory = use_signal(|| baseline.memory.clone());
    let mut monitoring = use_signal(|| overrides::INHERIT.to_owned());
    let mut active = use_signal(|| Tab::Userdata);
    // Tab whose fields rejected the last submit; cleared by the next one.
    let mut invalid = use_signal(|| None::<Tab>);
    let mut busy = use_signal(|| false);
    let mut stopping = use_signal(|| false);
    let mut generation = use_signal(|| 0u64);
    let mut error = use_signal(String::new);
    let is_oci = vm["spec"]["rootfs"]["kind"] == "oci";
    let has_network = vm["spec"]["network"].is_object();
    let userdata_asset = vm["spec"]["userdata_asset"].as_str().map(str::to_owned);
    let path = format!("/v1/vms/{}/actions", encode(&text(&vm, "id")));
    let start_path = path.clone();
    let can_stop = !vm["spec"]["socket"].is_string()
        && matches!(vm["state"].as_str(), Some("starting" | "running"));
    rsx! {
        style { {include_str!("style.css")} }
        Modal { title: "Start with overrides", onclose: move |_| { if !busy() { onclose.call(()); } },
            form { class: "modal-form", onsubmit: move |event| {
                event.prevent_default();
                if busy() { return; }
                let draft = Draft { command: command(), environment: environment(), userdata: userdata(), metadata: metadata(), vcpus: vcpus(), memory: memory(), monitoring: monitoring() };
                let mut body = json!({"action":"start"});
                match draft.build(&baseline) {
                    Ok(Some(overrides)) => body["overrides"] = overrides,
                    Ok(None) => {}
                    Err((tab, message)) => { invalid.set(Some(tab)); active.set(tab); error.set(message); return; }
                }
                invalid.set(None);
                let path = start_path.clone();
                generation += 1;
                let attempt = generation();
                let session = auth.session_revision();
                busy.set(true); error.set(String::new());
                spawn(async move {
                    let result = request("POST", &path, Some(body), &auth.csrf()).await;
                    if generation() != attempt { return; }
                    if auth.session_revision() != session { busy.set(false); return; }
                    match result {
                        Ok(_) => onstarted.call(()), Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
                div { class: "modal-form-body",
                    p { class: "small muted", "Overrides apply to this run only and are recorded with it in History. Unchanged tabs use the VM definition." }
                    TabBar { tabs: Tab::shown(is_oci, has_network), active: active(), invalid: invalid(), onselect: move |tab| active.set(tab) }
                    Notice { message: error() }
                    div { class: "run-start-panel",
                        match active() {
                            Tab::Userdata => rsx! {
                                if let Some(id) = userdata_asset.clone() { userdata::AssetNote { id } }
                                CodeEditor { label: "Userdata", show_label: false, id: "run-userdata", value: userdata, syntax: Syntax::Shell, rows: 10, disabled: busy() }
                            },
                            Tab::Environment => rsx! { environment::EnvironmentRows { rows: environment } },
                            Tab::Resources => rsx! {
                                div { class: "run-start-resources",
                                    Field { label: "vCPUs", id: "run-vcpus", value: vcpus, kind: "number", disabled: busy() }
                                    Field { label: "Memory (MiB)", id: "run-memory", value: memory, kind: "number", disabled: busy() }
                                }
                            },
                            Tab::Command => rsx! { Editor { label: "Command (JSON array)", id: "run-command", value: command, rows: 3, disabled: busy() } },
                            Tab::Metadata => rsx! { Editor { label: "Metadata (JSON)", id: "run-metadata", value: metadata, rows: 8, disabled: busy() } },
                            Tab::Network => rsx! {
                                fieldset { disabled: busy(), legend { "Monitoring" }
                                    div { class: "radio-group", role: "radiogroup", "aria-label": "Monitoring",
                                        for (value, label) in [(overrides::INHERIT, "VM setting"), ("off", "Off"), ("metadata", "Metadata"), ("pcap", "Metadata + pcap")] {
                                            label { input { r#type: "radio", name: "run-monitoring", value, checked: monitoring() == value,
                                                onchange: move |_| monitoring.set(value.into()) } "{label}"
                                                if value == overrides::INHERIT { small { class: "muted", "{overrides::level_label(&baseline.monitoring)}" } }
                                            }
                                        }
                                    }
                                }
                                p { class: "small muted", "Nothing is sent unless you change it." }
                            },
                        }
                    }
                }
                div { class: "actions end",
                    if busy() {
                        button { r#type: "button", class: "danger subtle", disabled: stopping() || !can_stop,
                            onclick: move |_| {
                                if stopping() || !can_stop { return; }
                                let path = path.clone();
                                generation += 1;
                                let attempt = generation();
                                let session = auth.session_revision();
                                stopping.set(true); error.set(String::new());
                                spawn(async move {
                                    let result = request("POST", &path, Some(json!({"action":"stop"})), &auth.csrf()).await;
                                    if generation() != attempt { return; }
                                    stopping.set(false); busy.set(false);
                                    if auth.session_revision() != session { return; }
                                    match result {
                                        Ok(_) => onstopped.call(()), Err(message) => error.set(message),
                                    }
                                });
                            },
                            if stopping() { "Stopping…" } else { "Force Stop" }
                        }
                    }
                    button { r#type: "button", disabled: busy(), onclick: move |_| onclose.call(()), "Cancel" }
                    button { r#type: "submit", class: "primary", disabled: busy(), if busy() { "Starting…" } else { "Start run" } }
                }
            }
        }
    }
}
