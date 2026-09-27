use crate::{advanced, attachments, tabs};
use dioxus::prelude::*;
use firemage_webui_provider_api::text;
use firemage_webui_routes::{AdvancedTab, OverviewTab, VmTab};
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
    #[props(default = true)] runs_loaded: bool,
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
            VmTab::Serial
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
                dt { "Guest address" }
                dd { r#"{vm["spec"]["network"]["address"].as_str().unwrap_or("None")}"# }
                dt { "Boot files" }
                dd { r#"{vm["spec"]["files"].as_array().map_or(0,Vec::len)}"# }
                dt { "Userdata" }
                dd { if vm["spec"]["userdata"].is_string() { "Provided" } else { "None" } }
                dt { "Owner" }
                dd { class: "mono small", r#"{vm["owner_id"].as_str().unwrap_or_default()}"# }
            }
        },
        VmTab::Overview(OverviewTab::Configuration) => {
            rsx! { firemage_webui_view_vm_transfer::Configuration { vm, onchanged } }
        }
        VmTab::Overview(OverviewTab::Isolation) => {
            rsx! { firemage_webui_view_security::Security { vm, onchanged } }
        }
        VmTab::Attachments => rsx! { attachments::Attachments { vm, onedit } },
        VmTab::Boot => rsx! { firemage_webui_view_boot::Boot { vm, onchanged } },
        VmTab::Environment => {
            rsx! { firemage_webui_view_environment::Environment { vm, onchanged } }
        }
        VmTab::Egress => rsx! { firemage_webui_view_egress::Egress { vm, onchanged } },
        VmTab::Serial => rsx! { firemage_webui_view_serial::Serial { vm, run: run_id, live } },
        VmTab::Network(tab) => {
            rsx! { firemage_webui_view_vm_network::Network { vm, run: run_id, tab, live, onchanged } }
        }
        VmTab::WebShell => rsx! { firemage_webui_view_web_shell::WebShell { vm, onchanged } },
        VmTab::Files => {
            rsx! { firemage_webui_view_guest_files::GuestFiles { vm, run: run_id, run_state } }
        }
        VmTab::Snapshots => rsx! { firemage_webui_page_snapshots::VmSnapshots { vm, onchanged } },
        VmTab::History => rsx! { firemage_webui_view_vm_runs::RunHistory { vm, onchanged } },
        VmTab::Advanced(AdvancedTab::Metadata) => rsx! {
            tabs::Metadata { id, initial: vm["spec"]["metadata"].clone(), onchanged }
        },
        VmTab::Advanced(AdvancedTab::FirecrackerLogs) => {
            rsx! { firemage_webui_view_serial::FirecrackerLogs { id, run: run_id, live } }
        }
        VmTab::Advanced(AdvancedTab::FirecrackerApi) => {
            rsx! { advanced::Advanced { id, onchanged } }
        }
    }
}

/// Top-level tab row plus the sub tab bar for grouped tabs; Snapshots and History follow the type.
#[component]
pub fn TabRows(active: VmTab, is_job: bool, onselect: EventHandler<VmTab>) -> Element {
    rsx! {
        div { class: "tabs scroll",
            for selected in VmTab::ALL.into_iter().filter(|tab| tab.is_shown_for(is_job)) {
                button {
                    class: if active.group() == selected { "active" } else { "" },
                    onclick: move |_| onselect.call(selected),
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
