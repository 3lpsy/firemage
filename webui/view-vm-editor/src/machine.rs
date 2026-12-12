use crate::fields::Fields;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;

/// Name and capacity row, the type radios and one compact runtime / isolation line whose
/// Change buttons reveal the radio groups; both are fixed once the VM exists.
#[component]
pub fn Machine(
    fields: Fields,
    existing: bool,
    #[props(default)] active: bool,
    #[props(default)] previous: Option<String>,
) -> Element {
    let Fields {
        name,
        description,
        vcpus,
        memory,
        mut keep_latest,
        mut mode,
        mut kind,
        isolation,
        socket,
        mut terminal,
        mut web_terminal,
        mut guest_agent,
        mut memory_reclaim,
        ..
    } = fields;
    let effective = crate::spec::effective_kind(&kind(), &(fields.source)(), &mode());
    let mut runtime_open = use_signal(|| false);
    let mut isolation_open = use_signal(|| false);
    rsx! {
        div { class: "vm-form-machine",
            Field { label: "Name", id: "vm-name", value: name, required: true, placeholder: "build-runner" }
            Field { label: "vCPUs", id: "vm-cpus", value: vcpus, kind: "number", required: true, disabled: active }
            Field { label: "Memory (MiB)", id: "vm-memory", value: memory, kind: "number", required: true, disabled: active }
        }
        AliasHint { kind: "VM name", value: name(), previous }
        Field { label: "Description", id: "vm-description", value: description, placeholder: "What this VM is for" }
        if existing { p { class: "small muted", "Name and description apply now. vCPU count, memory and VM type require restart." } }
        div { class: "radio-group vm-form-kind",
            for (value, label) in [("job", "Job"), ("persistent", "Persistent")] {
                label { input { r#type: "radio", name: "vm-kind", value, checked: effective == value, disabled: active,
                    onchange: move |_| kind.set(value.into()) } "{label}" }
            }
        }
        p { class: "small muted", "A Job boots a fresh clone of its base disk for every run and keeps each run's disk, serial output and exit code in History. A Persistent VM keeps one live disk across starts." }
        if effective == "job" {
            div { class: "vm-form-machine",
                label { class: "field", r#for: "vm-keep-latest", span { "Keep latest runs" }
                    input { id: "vm-keep-latest", r#type: "number", min: "1", max: "{firemage_wire::MAX_KEEP_LATEST}", step: "1", placeholder: "All",
                        value: "{keep_latest}", oninput: move |e| keep_latest.set(e.value()) } }
            }
            p { class: "small muted", "Older finished runs are deleted as runs finish or start. Blank keeps every run." }
        }
        p { class: "small muted vm-form-machine-line",
            span { "Runtime: {runtime_label(&mode())}" }
            if !existing { button { r#type: "button", class: "link", "aria-label": "Change runtime", "aria-expanded": "{runtime_open}", onclick: move |_| runtime_open.toggle(), "Change" } }
            span { "· Isolation: {isolation_label(&mode(), &isolation())}" }
            if !existing && mode() != "socket" { button { r#type: "button", class: "link", "aria-label": "Change isolation", "aria-expanded": "{isolation_open}", onclick: move |_| isolation_open.toggle(), "Change" } }
        }
        if existing { p { class: "small muted", "Runtime and isolation were fixed when this VM was created." } }
        if runtime_open() && !existing {
            fieldset { legend { "Runtime" },
                div { class: "radio-group",
                    for (value, label) in [("managed", "Managed by Firemage"), ("socket", "Bring your own socket")] {
                        label { input { r#type: "radio", name: "runtime-mode", value, checked: mode() == value,
                            onchange: move |_| { mode.set(value.into()); if value == "socket" { terminal.set(false); web_terminal.set(false); guest_agent.set(false); memory_reclaim.set(false); } } } "{label}" }
                    }
                }
            }
        }
        if mode() == "socket" {
            Field { label: "Firecracker socket on host", id: "vm-socket", value: socket, disabled: existing, required: true }
            p { class: "small muted", "External process mode requires server opt-in. The process owner manages isolation and limits." }
        } else if isolation_open() && !existing {
            firemage_webui_component_security::IsolationMode { value: isolation }
        }
    }
}

fn runtime_label(mode: &str) -> &'static str {
    if mode == "socket" {
        "Bring your own socket"
    } else {
        "Managed by Firemage"
    }
}

/// An attached socket leaves isolation to the external process.
fn isolation_label(mode: &str, isolation: &str) -> &'static str {
    match (mode, isolation) {
        ("socket", _) => "External",
        (_, "trusted") => "Trusted host process",
        _ => "Jailed",
    }
}
