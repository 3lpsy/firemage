use crate::{TerminalFields, TerminalForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Field, Info};

#[component]
pub fn Settings(
    enabled: Signal<bool>,
    command: Signal<String>,
    /// Default user and configured sessions.
    sessions: Signal<TerminalForm>,
    #[props(default)] disabled: bool,
    #[props(default)] command_disabled: bool,
) -> Element {
    rsx! {
        div { class: "switch-row",
            span { class: "actions",
                label { r#for: "vm-web-terminal", "Enable shell access" }
                Info { title: "Shell access",
                    "Allows interactive shells from the browser and CLI. Access is opt in and requires a compatible guest helper and kernel. Changing the default command, user or sessions affects future shells; existing sessions keep what they started with."
                }
            }
            input { id: "vm-web-terminal", class: "toggle-switch", r#type: "checkbox", role: "switch", checked: enabled(), disabled,
                onchange: move |event| enabled.set(event.checked()) }
        }
        p { class: "small muted", "Interactive guest shells in the browser and CLI." }
        if enabled() {
            Field { label: "Shell command (JSON arguments)", id: "vm-shell-command", value: command, disabled: command_disabled, placeholder: r#"["/bin/sh", "-i"]"# }
            TerminalFields { form: sessions, disabled: command_disabled }
        }
    }
}
