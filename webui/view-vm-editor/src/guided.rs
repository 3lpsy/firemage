use crate::{
    fields::Fields,
    sections::{self, Section},
};
use dioxus::prelude::*;
use firemage_webui_component_code::{CodeEditor, Syntax};
use firemage_webui_component_controls::*;
use serde_json::Value;

#[component]
pub fn Guided(
    fields: Fields,
    base: Signal<Value>,
    existing: bool,
    vm_id: String,
    vm: Value,
    updates: Value,
    owner: String,
    onconfigure: EventHandler<String>,
) -> Element {
    let active = existing && !is_vm_stopped(&vm);
    let blocked = |field: &str| active && !is_vm_update_allowed(&vm, &updates, field);
    let networks =
        use_resource(|| async { firemage_webui_provider_api::get("/v1/networks").await });
    let assets = use_resource(|| async { firemage_webui_provider_api::get("/v1/assets").await });
    let network_name = networks
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(|value| value.as_array())
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["id"] == (fields.network)())
                .or_else(|| rows.iter().find(|row| row["name"] == (fields.network)()))
        })
        .and_then(|row| row["name"].as_str())
        .unwrap_or("Selected network")
        .to_owned();
    let network_summary = if (fields.network)().is_empty() {
        "No network".into()
    } else {
        [network_name, (fields.address)(), (fields.address6)()]
            .into_iter()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let workload_summary: String = if (fields.source)() != "oci" {
        "Guest managed"
    } else if (fields.command)().trim().is_empty() {
        "Image command"
    } else {
        "Command override"
    }
    .into();
    let mut terminal = fields.terminal;
    let attachments = fields.attachments;
    let count = |key: &str| base.read()[key].as_array().map_or(0, Vec::len);
    let environment_count = base.read()["environment"]
        .as_object()
        .map_or(0, serde_json::Map::len);
    let userdata_alias = assets
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(|rows| {
            rows.as_array()?
                .iter()
                .find(|row| row["id"] == (fields.userdata_asset)())
        })
        .and_then(|row| row["alias"].as_str().map(str::to_owned));
    let boot_summary = boot_summary(
        count("files"),
        (fields.userdata_from_asset)(),
        !(fields.userdata)().is_empty(),
        userdata_alias.as_deref(),
    );
    let volumes_available =
        crate::spec::effective_kind(&(fields.kind)(), &(fields.source)(), &(fields.mode)())
            == "persistent"
            && (fields.mode)() != "socket";
    let egress_summary = if !firemage_webui_view_egress::policy_ids(&base.read()).is_empty() {
        "Ordered policies"
    } else {
        "No outbound access"
    };
    rsx! {
                Section { spec: sections::MACHINE, summary: machine_summary(&(fields.kind)(), &(fields.source)(), &(fields.mode)(), &(fields.isolation)()),
                    crate::machine::Machine { fields, existing, active, previous: vm["spec"]["name"].as_str().map(str::to_owned) }
                }
                Section { spec: sections::MEMORY_MANAGEMENT, summary: if (fields.memory_reclaim)() { "Reclaim enabled" } else { "Disabled" },
                    vm: vm.clone(), field: "memory_management", restart: true, disabled: active,
                    firemage_webui_component_boot::MemoryManagementFields { enabled: fields.memory_reclaim, disabled: active || (fields.mode)() == "socket" }
                }
                Section { spec: sections::STORAGE, summary: format!("{} · {} additional drives", (fields.source)(), count("drives")),
                    vm: vm.clone(), field: "drives", restart: true, disabled: active,
                    crate::storage::Storage { fields, existing, owner: owner.clone(), onconfigure }
                }
                Section { spec: sections::WORKLOAD, summary: workload_summary,
                    vm: vm.clone(), field: "workload", restart: true, disabled: active,
                    crate::workload::Workload { fields }
                }
                Section { spec: sections::NETWORK, summary: network_summary,
                    crate::network::NetworkFields { fields, vm_id: vm_id.clone(), vm: vm.clone(), updates: updates.clone() }
                    if existing { p { class: "small", a { href: "/vms/{vm_id}/hardware", target: "_blank", rel: "noopener", "Manage hardware access" } span { class: "muted", " · Opens in a new tab; changes apply now." } } }
                }
                Section { spec: sections::EGRESS, summary: egress_summary,
                    disabled: blocked("egress_policies") && blocked("socks_listener"),
                    crate::egress::EgressFields { fields, base, owner, vm: vm.clone(), updates: updates.clone(), oncreate: move |_| onconfigure.call("egress".into()) }
                }
                Section { spec: sections::ENVIRONMENT, summary: format!("{environment_count} variables"),
                    vm: vm.clone(), field: "environment", restart: true, disabled: active,
                    p { class: "small muted", "Set plain values or references to named secrets." }
                    button { r#type: "button", onclick: move |_| onconfigure.call("environment".into()), "Configure environment" }
                }
                Section { spec: sections::ATTACHMENTS, summary: format!("{} files and secrets", attachments.read().len()),
                    vm: vm.clone(), field: "attachments", restart: true, disabled: active,
                    firemage_webui_component_asset_attachments::Attachments { value: attachments }
                }
                Section { spec: sections::MOUNTS, summary: format!("{} synchronized mounts", fields.mounts.read().len()),
                    vm: vm.clone(), updates: updates.clone(), field: "mounts", disabled: blocked("mounts"),
                    if active { p { class: "small muted", "Applying mount changes pauses the workload while files synchronize." } }
                    firemage_webui_component_mounts::MountFields { value: fields.mounts, managed_init: fields.mount_init, custom_image: (fields.source)() != "oci", init_disabled: active, read_only_locked: active }
                }
                Section { spec: sections::VOLUMES, summary: firemage_webui_component_volumes::summary(&fields.volumes.read()),
                    vm: vm.clone(), field: "volumes", restart: true, disabled: active,
                    firemage_webui_component_volumes::VolumeFields { value: fields.volumes, vm_id: vm_id.clone(), available: volumes_available }
                }
                Section { spec: sections::SERVICES, summary: format!("{} published routes", fields.services.read().len()),
                    vm: vm.clone(), updates: updates.clone(), field: "services", disabled: blocked("services"),
                    firemage_webui_component_services::ServiceFields { value: fields.services, vm_id: vm_id.clone() }
                }
                Section { spec: sections::BOOT, summary: boot_summary,
                    vm: vm.clone(), field: "files", restart: true, disabled: active,
                    Field { label: "Boot arguments", id: "vm-boot-args", value: fields.boot_args }
                    firemage_webui_component_boot::UserdataSource { id: "vm-userdata", script: fields.userdata, asset: fields.userdata_asset, refresh: fields.userdata_asset_refresh, from_asset: fields.userdata_from_asset, rows: 6, new_tab: true }
                    button { r#type: "button", onclick: move |_| onconfigure.call("boot".into()), "Configure boot inputs" }
                }
                Section { spec: sections::SECURITY, summary: (fields.isolation)(),
                    if (fields.isolation)() == "jailed" && (fields.mode)() == "managed" {
                        p { class: "small muted", "Limit the host Firecracker process's memory overhead, CPU, threads and files." }
                        p { class: "small muted", "CPU quota can apply now. Other limits require restart." }
                        button { r#type: "button", disabled: blocked("security.cpu_percent"), onclick: move |_| onconfigure.call("security".into()), "Configure host limits" }
                    } else { p { class: "small muted", "Host limits are managed by Firemage for jailed VMs only." } }
                }
                Section { spec: sections::METADATA, summary: if (fields.metadata)().trim().is_empty() { "Not configured" } else { "Configured" },
                    vm: vm.clone(), field: "metadata", restart: true, disabled: active,
                    CodeEditor { label: "Metadata JSON (optional)", id: "vm-metadata", value: fields.metadata, syntax: Syntax::Json, rows: 8 }
                    p { class: "small muted", "Native MMDS requires IPv4; use a dual-stack network when you also need IPv6. Use Advanced → Metadata to update it while running." }
                }
                Section { spec: sections::TERMINAL, summary: if (fields.web_terminal)() { "Shell access enabled" } else if terminal() { "Serial input enabled" } else { "Disabled" },
                    label { class: "switch-row",
                        span { "Enable guest serial input" }
                        input { id: "vm-terminal", class: "toggle-switch", r#type: "checkbox", role: "switch", checked: terminal(), disabled: active || (fields.mode)() == "socket",
                            onchange: move |event| terminal.set(event.checked()) }
                    }
                    p { class: "small muted", "A managed guest must provide a console on ttyS0." }
                    VmUpdateHint { vm: vm.clone(), field: "terminal", restart: true }
                    VmUpdateHint { vm: vm.clone(), status: updates.clone(), field: "web_terminal" }
                    firemage_webui_component_web_shell::Settings { enabled: fields.web_terminal, command: fields.shell_command, sessions: fields.shell_sessions, disabled: (fields.mode)() == "socket" || blocked("web_terminal"), command_disabled: (fields.mode)() == "socket" || blocked("web_terminal.command") }
                    if (fields.web_terminal)() { VmUpdateHint { vm: vm.clone(), status: updates.clone(), field: "web_terminal.command" } }
                }
                crate::guest_agent::GuestAgent { fields, vm: vm.clone(), active }
    }
}

/// Boot inputs summary: "2 inline files · Userdata asset agent-init" or "· Userdata configured".
pub fn boot_summary(
    files: usize,
    from_asset: bool,
    has_script: bool,
    alias: Option<&str>,
) -> String {
    let userdata = match (from_asset, alias) {
        (true, Some(alias)) => format!(" · Userdata asset {alias}"),
        (true, None) => " · Userdata asset".into(),
        (false, _) if has_script => " · Userdata configured".into(),
        (false, _) => String::new(),
    };
    format!("{files} inline files{userdata}")
}

fn kind_label(kind: &str) -> &'static str {
    if kind == "job" { "Job" } else { "Persistent" }
}

/// Machine section summary: "Job · Managed · Jailed" (an attached socket reads "Socket · External").
pub fn machine_summary(kind: &str, source: &str, mode: &str, isolation: &str) -> String {
    let kind = kind_label(crate::spec::effective_kind(kind, source, mode));
    if mode == "socket" {
        return format!("{kind} · Socket · External");
    }
    let isolation = if isolation == "trusted" {
        "Trusted"
    } else {
        "Jailed"
    };
    format!("{kind} · Managed · {isolation}")
}
