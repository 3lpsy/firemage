use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Status};
use firemage_webui_provider_api::text;
use firemage_webui_routes::{VmTab, vm_tab_path};
use serde_json::Value;

/// Title row plus, on the full page, one meta line (ID, run, summary, description); the side
/// panel keeps its stacked layout. `actions` fills the title row's right side (run controls).
#[component]
pub fn Header(
    vm: Value,
    full_page: bool,
    active_tab: VmTab,
    run: Option<Value>,
    latest: Option<Value>,
    #[props(default = true)] runs_loaded: bool,
    network_name: String,
    actions: Element,
    onclose: EventHandler<()>,
) -> Element {
    let id = text(&vm, "id");
    let state = firemage_webui_component_controls::vm_status(&vm);
    let kind = vm["spec"]["kind"]
        .as_str()
        .unwrap_or("persistent")
        .to_owned();
    let is_job = kind == "job";
    let run_line = if is_job && runs_loaded {
        run_line(&id, active_tab, run.as_ref(), latest.as_ref())
    } else {
        rsx! {}
    };
    let full_page_path = vm_tab_path(
        &id,
        active_tab,
        run.as_ref().map(|run| text(run, "id")).as_deref(),
    );
    rsx! {
        div { class: "heading compact",
            div {
                h2 { r#"{vm["spec"]["name"].as_str().unwrap_or_default()}"# }
                if full_page { Status { value: state.clone() } }
                span { class: "status status-{kind}", "aria-label": "VM type", span { class: "status-dot" } if is_job { "Job" } else { "Persistent" } }
                if !full_page { span { class: "mono small muted vm-id", "{id}" } }
            }
            div { class: "actions",
                {actions}
                if !full_page {
                    Link { class: "icon-button", to: format!("/{full_page_path}"), title: "Open full page", "aria-label": "Open full page", Icon { name: "external", size: 16 } }
                }
                button { class: "icon-button", "aria-label": "Close VM details", onclick: move |_| onclose.call(()), Icon { name: "close" } }
            }
        }
        if full_page {
            div { class: "vm-meta",
                span { class: "mono", "{id}" }
                {run_line}
                span { strong { r#"{vm["spec"]["vcpus"]}"# } " vCPUs" }
                span { strong { r#"{vm["spec"]["memory_mib"]} MiB"# } " memory" }
                if vm["spec"]["network"].is_object() { span { strong { "{network_name}" } " network" } } else { span { "{network_name}" } }
                for (field, label) in [("address", "IPv4"), ("address6", "IPv6")] {
                    if let Some(address) = vm["spec"]["network"][field].as_str() {
                        span { class: "vm-guest-address", strong { "{address}" } " {label}" }
                    }
                }
                span { strong { "{isolation_label(&vm)}" } " isolation" }
                if let Some(description) = vm["spec"]["description"].as_str() {
                    span { class: "vm-description", title: "{description}", "{description}" }
                }
            }
        } else {
            Status { value: state }
            {run_line}
        }
    }
}

/// Display name of the VM's host isolation mode for the meta line.
fn isolation_label(vm: &Value) -> &'static str {
    match vm["spec"]["security"]["mode"].as_str() {
        Some("trusted") => "Trusted",
        Some("external") => "External",
        _ => "Jailed",
    }
}

/// A Job's run segment: the scoped run with a Latest link, else the latest run or "No runs yet".
fn run_line(
    id: &str,
    active_tab: VmTab,
    scoped: Option<&Value>,
    latest: Option<&Value>,
) -> Element {
    let history = format!("/{}", vm_tab_path(id, VmTab::History, None));
    let unscoped = format!("/{}", vm_tab_path(id, active_tab, None));
    rsx! {
        span { class: "run-line", "data-run-line": "",
            match (scoped, latest) {
                (Some(run), _) => rsx! {
                    strong { "Run #{run[\"number\"]}" }
                    Status { value: text(run, "state") }
                    {exit(run)}
                    Link { to: unscoped, "Latest" }
                },
                (None, Some(run)) => rsx! {
                    span { "Latest run " strong { "#{run[\"number\"]}" } }
                    Status { value: text(run, "state") }
                    {exit(run)}
                },
                (None, None) => rsx! { span { "No runs yet" } },
            }
            Link { to: history, "History" }
        }
    }
}

fn exit(run: &Value) -> Element {
    match run["exit_code"].as_i64() {
        Some(code) => rsx! { span { class: "mono", "exit {code}" } },
        None => rsx! {},
    }
}
