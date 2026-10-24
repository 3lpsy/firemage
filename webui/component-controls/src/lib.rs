//! Form controls, dialogs, notices, and compact resource summaries.
use dioxus::prelude::*;
mod alias_hint;
mod clipboard;
mod focus;
mod icon;
mod menu;
mod outbound;
mod pagination;
mod resource_select;
mod secret_field_label;
mod section;
mod terminal_keys;
mod vm_preferences;
mod vm_shutdown;
mod vm_updates;
pub use alias_hint::{ALIAS_HINT, AliasHint};
pub use clipboard::{CopyButton, CopySource, terminal_copy_binder};
pub use icon::Icon;
pub use menu::{Menu, MenuItem};
pub use outbound::{OutboundConnectionField, OutboundProxyChoice};
pub use pagination::{PageState, Pager, Pagination, use_pagination};
pub use resource_select::ResourceSelect;
pub use secret_field_label::SecretFieldLabel;
pub use section::{IconButton, RowDisclosure, SectionHeading};
pub use terminal_keys::{TerminalKeys, terminal_interaction_binder};
pub use vm_preferences::VmPreferences;
pub use vm_shutdown::{is_vm_shutting_down, vm_status};
pub use vm_updates::{VmUpdateHint, is_vm_stable, is_vm_stopped, is_vm_update_allowed};
/// Human byte size with one decimal above 1 KiB: `1.5 KiB`, `3.0 GiB`.
pub fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
#[component]
pub fn Field(
    label: String,
    id: String,
    value: Signal<String>,
    #[props(default = "text".into())] kind: String,
    #[props(default)] placeholder: String,
    #[props(default)] required: bool,
    #[props(default)] disabled: bool,
) -> Element {
    rsx! {
        label { class: "field", r#for: "{id}",
            span { "{label}" }
            input {
                id: "{id}",
                r#type: "{kind}",
                value: "{value}",
                placeholder: "{placeholder}",
                required,
                disabled,
                oninput: move |e| value.set(e.value()),
            }
        }
    }
}
#[component]
pub fn Editor(
    label: String,
    id: String,
    value: Signal<String>,
    #[props(default = 12)] rows: u32,
    #[props(default)] disabled: bool,
) -> Element {
    rsx! {
        label { class: "field", r#for: "{id}",
            span { "{label}" }
            textarea {
                class: "code-editor",
                id: "{id}",
                rows,
                spellcheck: "false",
                value: "{value}",
                disabled,
                oninput: move |e| value.set(e.value()),
            }
        }
    }
}
#[component]
pub fn Notice(
    message: String,
    #[props(default)] success: bool,
    #[props(default = true)] autoscroll: bool,
) -> Element {
    if message.is_empty() {
        return rsx! {};
    }
    rsx! {
        div {
            key: "{message}",
            class: if success { "notice success" } else { "notice error" },
            role: if success { "status" } else { "alert" },
            onmounted: move |event| async move {
                if !success && autoscroll { let _ = event.scroll_to(dioxus::html::ScrollBehavior::Instant).await; }
            },
            "{message}"
        }
    }
}
#[component]
pub fn Info(title: String, children: Element) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        button {
            class: "info-button",
            r#type: "button",
            title: "{title}",
            "aria-label": "About {title}",
            onclick: move |_| open.set(true),
            "i"
        }
        if open() {
            Modal { title: title.clone(), onclose: move |_| open.set(false),
                div { class: "explanation", {children} }
            }
        }
    }
}
#[component]
pub fn Modal(title: String, onclose: EventHandler<()>, children: Element) -> Element {
    let previous = use_hook(focus::active);
    use_drop(move || {
        if let Some(element) = previous {
            let _ = element.focus();
        }
    });
    rsx! {
        div { class: "modal-backdrop", onclick: move |event| {
            event.prevent_default();
            onclose.call(());
        },
            div {
                class: "modal",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "{title}",
                tabindex: "-1",
                onmounted: move |event| async move {
                    let _ = event.set_focus(true).await;
                },
                onclick: move |event| {
                    if focus::is_outer_label_click(&event.data()) { event.prevent_default(); }
                    event.stop_propagation();
                },
                onkeydown: move |e| {
                    if e.key() == Key::Escape {
                        e.stop_propagation();
                        onclose.call(());
                    } else if e.key() == Key::Tab {
                        e.prevent_default();
                        e.stop_propagation();
                        focus::trap_tab(e.modifiers().shift());
                    }
                },
                header {
                    h2 { "{title}" }
                    button {
                        class: "icon-button",
                        r#type: "button",
                        "aria-label": "Close dialog",
                        onclick: move |_| onclose.call(()),
                        Icon { name: "close" }
                    }
                }
                div { class: "modal-content", {children} }
            }
        }
    }
}
#[component]
pub fn Confirm(
    title: String,
    description: String,
    #[props(default = "Confirm".into())] label: String,
    onconfirm: EventHandler<()>,
    onclose: EventHandler<()>,
) -> Element {
    rsx! {
        Modal { title, onclose,
            p { class: "muted", "{description}" }
            div { class: "actions end",
                button { onclick: move |_| onclose.call(()), "Cancel" }
                button { class: "danger", onclick: move |_| onconfirm.call(()), "{label}" }
            }
        }
    }
}
#[component]
pub fn Status(value: String) -> Element {
    let label = if value == "shutting-down" {
        "Shutting down"
    } else {
        &value
    };
    rsx! {
        span { class: "status status-{value}",
            span { class: "status-dot" }
            "{label}"
        }
    }
}
#[component]
pub fn Empty(title: String, description: String) -> Element {
    rsx! {
        div { class: "empty",
            div { class: "empty-mark",
                Icon { name: "vms", size: 32 }
            }
            h3 { "{title}" }
            p { "{description}" }
        }
    }
}
#[component]
pub fn Metric(label: String, value: String, #[props(default)] unit: String) -> Element {
    rsx! {
        div { class: "metric",
            span { "{label}" }
            strong {
                "{value}"
                small { "{unit}" }
            }
        }
    }
}

pub use pagination::{CursorPager, CursorPagination, use_cursor_pagination};

mod resource_outbound;
pub use resource_outbound::{ConnectionDetails, ResourceConnectionField, ResourceSourceDetails};
