use crate::model::{LIMIT_FIELDS, MountForm};
use dioxus::prelude::*;
use firemage_webui_component_layout::SectionSpec;

pub const SOURCE: SectionSpec = SectionSpec::open("mount-section-source", "Source");
pub const SYNCHRONIZATION: SectionSpec =
    SectionSpec::open("mount-section-synchronization", "Synchronization");
pub const PERMISSIONS: SectionSpec =
    SectionSpec::open("mount-section-permissions", "Host permissions");
pub const LIMITS: SectionSpec = SectionSpec::closed("mount-section-limits", "Resource limits");
pub const SECTIONS: &[SectionSpec] = &[SOURCE, SYNCHRONIZATION, PERMISSIONS, LIMITS];

#[component]
pub fn Input(
    label: String,
    value: String,
    onchange: EventHandler<String>,
    #[props(default)] disabled: bool,
) -> Element {
    let id = format!("mount-{}", label.to_ascii_lowercase().replace(' ', "-"));
    rsx! { label { class: "field", r#for: id.clone(), span { "{label}" } input { id, value, disabled, oninput: move |event| onchange.call(event.value()) } } }
}

#[component]
pub fn Synchronization(mut form: Signal<MountForm>) -> Element {
    let mut exclude = use_signal(|| false);
    rsx! {
        label { class: "field", r#for: "mount-conflict", span { "Conflict winner" }
            select { id: "mount-conflict", value: form().conflict, onchange: move |e| form.write().conflict = e.value(),
                option { value: "host-wins", selected: form().conflict == "host-wins", "Host" } option { value: "vm-wins", selected: form().conflict == "vm-wins", "VM" }
            }
        }
        p { class: "small muted", "The winner applies when both sides changed the same path. Unrelated changes sync in both directions." }
        div { class: "tabs", role: "tablist", "aria-label": "Path filters",
            for (is_exclude, label, id) in [(false, "Include", "mount-include-tab"), (true, "Exclude", "mount-exclude-tab")] {
                button { id, r#type: "button", role: "tab", class: if exclude() == is_exclude { "active" } else { "" },
                    "aria-selected": exclude() == is_exclude, "aria-controls": "mount-filter-panel",
                    onclick: move |_| exclude.set(is_exclude), "{label}" }
            }
        }
        div { id: "mount-filter-panel", role: "tabpanel", "aria-labelledby": if exclude() { "mount-exclude-tab" } else { "mount-include-tab" },
            if exclude() {
                label { class: "field", r#for: "mount-ignore", span { "Exclude patterns, one per line" }
                    textarea { id: "mount-ignore", rows: "5", value: form().ignores, oninput: move |e| form.write().ignores = e.value() }
                }
            } else {
                label { class: "field", r#for: "mount-include", span { "Include patterns, one per line" }
                    textarea { id: "mount-include", rows: "5", value: form().includes, oninput: move |e| form.write().includes = e.value() }
                }
            }
        }
        p { class: "small muted", "Only included paths sync. Exclude rules run in order; the last match wins. Use !path to restore a path, including inside an excluded directory. ** includes everything; an empty Include list syncs nothing." }
        p { class: "small muted", "Both lists can change while VMs run. Resume or stop paused VMs first. Existing excluded files are kept." }

    }
}

#[component]
pub fn Permissions(mut form: Signal<MountForm>) -> Element {
    rsx! {
        div { class: "form-grid",
            Input { label: "UID", value: form().uid, onchange: move |v| form.write().uid = v }
            Input { label: "GID", value: form().gid, onchange: move |v| form.write().gid = v }
            Input { label: "File mode", value: form().file_mode, onchange: move |v| form.write().file_mode = v }
            Input { label: "Directory mode", value: form().directory_mode, onchange: move |v| form.write().directory_mode = v }
        }
        p { class: "small muted", "Use an identity permitted by the host. Guest permissions are configured on each VM attachment." }
        label { class: "field", r#for: "mount-xattrs", span { "Allowed user xattrs, one per line" }
            textarea { id: "mount-xattrs", rows: "2", value: form().xattrs, oninput: move |e| form.write().xattrs = e.value() }
        }
    }
}

#[component]
pub fn Limits(mut form: Signal<MountForm>) -> Element {
    rsx! {
        div { class: "form-grid",
            for (index, label) in LIMIT_FIELDS.into_iter().enumerate() {
                Input { key: "{index}", label, value: form().limits[index].clone(), onchange: move |v| form.write().limits[index] = v }
            }
        }
    }
}
