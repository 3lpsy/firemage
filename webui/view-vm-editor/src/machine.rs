use crate::fields::Fields;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;

#[component]
pub fn Machine(fields: Fields, existing: bool) -> Element {
    let Fields {
        name,
        vcpus,
        memory,
        mut mode,
        mut kind,
        isolation,
        socket,
        mut terminal,
        mut web_terminal,
        ..
    } = fields;
    let effective = crate::spec::effective_kind(&kind(), &(fields.source)(), &mode());
    rsx! {
        div { class: "vm-form-machine",
            Field { label: "Name", id: "vm-name", value: name, required: true, placeholder: "build-runner" }
            Field { label: "vCPUs", id: "vm-cpus", value: vcpus, kind: "number", required: true }
            Field { label: "Memory (MiB)", id: "vm-memory", value: memory, kind: "number", required: true }
        }
        fieldset { legend { "Type" },
            div { class: "radio-group",
                for (value, label) in [("persistent", "Persistent"), ("job", "Job")] {
                    label { input { r#type: "radio", name: "vm-kind", value, checked: effective == value,
                        onchange: move |_| kind.set(value.into()) } "{label}" }
                }
            }
        }
        p { class: "small muted", "A Job boots a fresh clone of its base disk for every run and keeps each run's disk, serial output and exit code in History. A Persistent VM keeps one live disk across starts." }
        fieldset { disabled: existing, legend { "Runtime" },
            div { class: "radio-group",
                for (value, label) in [("managed", "Managed by Firemage"), ("socket", "Bring your own socket")] {
                    label { input { r#type: "radio", name: "runtime-mode", value, checked: mode() == value,
                        onchange: move |_| { mode.set(value.into()); if value == "socket" { terminal.set(false); web_terminal.set(false); } } } "{label}" }
                }
            }
        }
        if mode() == "socket" {
            Field { label: "Firecracker socket on host", id: "vm-socket", value: socket, disabled: existing, required: true }
            p { class: "small muted", "External process mode requires server opt-in. The process owner manages isolation and limits." }
        } else if !existing {
            firemage_webui_view_security::IsolationMode { value: isolation }
        }
        if existing { p { class: "small muted", "Runtime socket and isolation mode were fixed at creation." } }
    }
}
