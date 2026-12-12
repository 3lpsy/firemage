use crate::{SessionRow, TerminalForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::Info;

/// Default user and the Sessions table of the form's Terminal section.
#[component]
pub fn TerminalFields(form: Signal<TerminalForm>, #[props(default)] disabled: bool) -> Element {
    let count = form.read().sessions.len();
    rsx! {
        style { {include_str!("terminal_fields.css")} }
        fieldset { class: "shell-terminal-fields", disabled,
            label { class: "field", r#for: "vm-shell-user",
                span { "Default user" }
                input { id: "vm-shell-user", value: "{form.read().user}", placeholder: "root",
                    oninput: move |event| form.write().user = event.value() }
            }
            div { class: "actions",
                span { "Sessions" }
                Info { title: "Configured sessions",
                    "Named sessions the VM defines. The first attach starts one and later attaches reattach it. An empty command or user uses the shell command or default user. Clients cannot change what a configured session runs, and edits apply to sessions started afterwards."
                }
            }
            if count > 0 {
                table { class: "shell-session-table",
                    thead { tr { th { "Name" } th { "Command (JSON arguments)" } th { "User" } th {} } }
                    tbody {
                        for index in 0..count {
                            tr { key: "shell-session-{index}",
                                td { input { "aria-label": "Session {index + 1} name", value: "{form.read().sessions[index].name}", placeholder: "claude",
                                    oninput: move |event| form.write().sessions[index].name = event.value() } }
                                td { input { "aria-label": "Session {index + 1} command", value: "{form.read().sessions[index].command}", placeholder: "Shell command",
                                    oninput: move |event| form.write().sessions[index].command = event.value() } }
                                td { input { "aria-label": "Session {index + 1} user", value: "{form.read().sessions[index].user}", placeholder: "Default user",
                                    oninput: move |event| form.write().sessions[index].user = event.value() } }
                                td { button { r#type: "button", class: "danger subtle", "aria-label": "Remove session {index + 1}",
                                    onclick: move |_| { form.write().sessions.remove(index); }, "Remove" } }
                            }
                        }
                    }
                }
            }
            button { r#type: "button", onclick: move |_| form.write().sessions.push(SessionRow::default()), "+ Add session" }
        }
    }
}
