use crate::{advanced, attachments, tabs};
use dioxus::prelude::*;
use firemage_webui_component_controls::VmPreferences;
use firemage_webui_provider_api::text;
use firemage_webui_routes::{AdvancedTab, LogsTab, OverviewTab, StorageTab, VmTab};
use serde_json::Value;

/// Body of the selected VM tab; grouped tabs render their active sub tab. For a Job, `run` is
/// the run whose files and logs the run-bound tabs show (scoped, else latest).
#[component]
pub fn TabContent(
    vm: Value,
    tab: VmTab,
    network_name: String,
    is_job: bool,
    run: Option<Value>,
    #[props(default)] historical: bool,
    #[props(default = true)] runs_loaded: bool,
    /// Extra toolbar control (the run picker) for the Serial Output and Network tabs.
    #[props(default)]
    tools: Option<Element>,
    onchanged: EventHandler<()>,
    onedit: EventHandler<()>,
) -> Element {
    let id = vm["id"].as_str().unwrap_or_default().to_owned();
    let run_id = run.as_ref().map(|run| text(run, "id")).filter(|_| is_job);
    let run_state = run
        .as_ref()
        .map(|run| text(run, "state"))
        .filter(|_| is_job);
    let live = !is_job || !matches!(run_state.as_deref(), Some("stopped" | "failed"));
    if is_job
        && run.is_none()
        && matches!(
            tab,
            VmTab::Logs(LogsTab::Serial)
                | VmTab::Network(_)
                | VmTab::Files
                | VmTab::Advanced(AdvancedTab::FirecrackerLogs)
        )
    {
        return if runs_loaded {
            rsx! { p { class: "muted", "No runs yet. Start the Job to create its first run." } }
        } else {
            rsx! { p { role: "status", class: "muted", "Loading runs…" } }
        };
    }
    match tab {
        VmTab::Overview(OverviewTab::Resources) => rsx! {
            div { class: "heading compact vm-tab-heading", h3 { "Overview" } }
            dl { class: "key-values",
                dt { "Type" }
                dd { if is_job { "Job" } else { "Persistent" } }
                dt { "vCPUs" }
                dd { r#"{vm["spec"]["vcpus"]}"# }
                dt { "Memory" }
                dd { r#"{vm["spec"]["memory_mib"]} MiB"# }
                dt { "Root disk" }
                dd { r#"{vm["spec"]["rootfs"]["kind"].as_str().unwrap_or("External")}"# }
                dt { "Network" }
                dd { "{network_name}" }
                dt { "Guest addresses" }
                dd { class: "vm-guest-address",
                    for (field, label) in [("address", "IPv4"), ("address6", "IPv6")] {
                        if let Some(address) = vm["spec"]["network"][field].as_str() {
                            div { "{address}" span { class: "small muted", " {label}" } }
                        }
                    }
                    if !vm["spec"]["network"]["address"].is_string() && !vm["spec"]["network"]["address6"].is_string() { "None" }
                }
                dt { "Boot files" }
                dd { r#"{vm["spec"]["files"].as_array().map_or(0,Vec::len)}"# }
                dt { "Owner" }
                dd { class: "mono small", r#"{vm["owner_id"].as_str().unwrap_or_default()}"# }
            }
        },
        VmTab::Overview(OverviewTab::Configuration) => {
            rsx! { firemage_webui_component_vm_transfer::Configuration { vm, onchanged } }
        }
        VmTab::Overview(OverviewTab::Isolation) => {
            rsx! { firemage_webui_component_security::Security { vm, onchanged } }
        }
        VmTab::Storage(StorageTab::Attachments) => rsx! { attachments::Attachments { vm, onedit } },
        VmTab::Storage(StorageTab::Mounts) => {
            rsx! { firemage_webui_component_mounts::Mounts { vm, onchanged } }
        }
        VmTab::Storage(StorageTab::Volumes) => {
            rsx! { firemage_webui_component_volumes::Volumes { vm, is_job, onedit, onchanged } }
        }
        VmTab::Storage(StorageTab::RootDisk) => {
            rsx! { crate::root_disk::RootDisk { key: "{id}", vm, onchanged } }
        }
        VmTab::Services => {
            rsx! { firemage_webui_component_services::VmServices { vm, run: run_id, onchanged, tools } }
        }
        VmTab::Hardware => {
            rsx! { firemage_webui_component_hardware::VmHardwareView { vm, run: run_id, historical } }
        }
        VmTab::Boot(tab) => rsx! { firemage_webui_component_boot::Boot { vm, tab, onchanged } },
        VmTab::Credentials => {
            rsx! { firemage_webui_view_credentials::VmCredentials { key: "{id}", vm, onchanged } }
        }
        VmTab::Environment => {
            rsx! { firemage_webui_component_environment::Environment { vm, onchanged } }
        }
        VmTab::Egress(tab) => rsx! { firemage_webui_view_egress::Egress { vm, tab, onchanged } },
        VmTab::Logs(LogsTab::Serial) => {
            rsx! { firemage_webui_vm_serial::Serial { vm, run: run_id, live, tools } }
        }
        VmTab::Logs(LogsTab::VmLogs) => {
            rsx! { firemage_webui_vm_logs::VmLogs { key: "{id}", vm, run: run.filter(|_| is_job) } }
        }
        VmTab::Network(firemage_webui_routes::NetworkTab::Service) => rsx! {
            if vm["spec"]["services"].as_array().is_none_or(Vec::is_empty) { p { "No services attached. Previously recorded traffic remains available." } }
            div { class: "heading compact vm-tab-heading", h3 { "Service traffic" } if let Some(tools) = tools { {tools} } }
            {rsx! {firemage_webui_component_services::ServiceTraffic { key: "{id}-{run_id:?}", enabled: true, vm_id: Some(id), run: run_id }}}
        },
        VmTab::Network(tab) => {
            rsx! { firemage_webui_vm_network::Network { vm, run: run_id, tab, live, tools, onchanged } }
        }
        VmTab::WebShell => rsx! { firemage_webui_component_web_shell::WebShell { vm, onchanged } },
        VmTab::Files => {
            rsx! { firemage_webui_vm_guest_files::GuestFiles { vm, run: run_id, run_state } }
        }
        VmTab::Snapshots => rsx! { firemage_webui_view_snapshots::VmSnapshots { vm, onchanged } },
        VmTab::History => rsx! { firemage_webui_vm_runs::RunHistory { vm, onchanged } },
        VmTab::Advanced(AdvancedTab::Metadata) => rsx! {
            tabs::Metadata { id, initial: vm["spec"]["metadata"].clone(), onchanged }
        },
        VmTab::Advanced(AdvancedTab::FirecrackerLogs) => {
            rsx! { firemage_webui_vm_serial::FirecrackerLogs { id, run: run_id, live } }
        }
        VmTab::Advanced(AdvancedTab::FirecrackerApi) => {
            rsx! { advanced::Advanced { id, onchanged } }
        }
    }
}

/// Top-level tab row plus the sub tab bar for grouped tabs; Snapshots and History follow the type.
#[component]
pub fn TabRows(
    active: VmTab,
    is_job: bool,
    preferences: VmPreferences,
    onselect: EventHandler<VmTab>,
) -> Element {
    use_effect(use_reactive(
        (&active, &preferences),
        move |(active, preferences)| {
            if !active.sub_tabs().is_empty() {
                preferences.set(&active.group().slug(), &active.slug());
            }
        },
    ));
    rsx! {
        div { class: "tabs scroll",
            for selected in VmTab::ALL.into_iter().filter(|tab| tab.is_shown_for(is_job)) {
                button {
                    class: if active.group() == selected { "active" } else { "" },
                    onclick: {
                        let preferences = preferences.clone();
                        move |_| {
                            let saved = preferences.get(&selected.slug());
                            let destination = selected.sub_tabs().iter().copied()
                                .find(|tab| saved.as_deref() == Some(tab.slug().as_str()))
                                .unwrap_or(selected);
                            onselect.call(destination);
                        }
                    },
                    "{selected.group_label()}"
                }
            }
        }
        if !active.sub_tabs().is_empty() {
            div { class: "sub-tab-bar",
                div { class: "tabs",
                    for selected in active.sub_tabs().iter().copied() {
                        button {
                            class: if active == selected { "active" } else { "" },
                            onclick: move |_| onselect.call(selected),
                            "{selected.label()}"
                        }
                    }
                }
            }
        }
    }
}
