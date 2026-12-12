use crate::session_form::{self, LaunchFields, NAME_HINT};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Modal, Notice};
use firemage_webui_provider_api::{encode, request};
use firemage_wire::{ShellSessionDefinition, WebTerminal};

/// New session dialog: copy a configured or added session, adjust its launch, then add it.
/// `onlaunched` gets the stored name, which the caller attaches to.
#[component]
pub fn NewSession(
    vm: String,
    csrf: String,
    terminal: WebTerminal,
    added: Vec<ShellSessionDefinition>,
    onclose: EventHandler<()>,
    onlaunched: EventHandler<String>,
) -> Element {
    let mut from = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut fields = use_signal({
        let (terminal, added) = (terminal.clone(), added.clone());
        move || session_form::fields_from(&terminal, &added, "")
    });
    let mut expanded = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let problem = session_form::name_problem(&name(), &terminal, &added);
    let default_user = terminal.user.clone().unwrap_or_else(|| "root".into());
    let source = from();
    let launch = {
        let (vm, csrf) = (vm.clone(), csrf.clone());
        move |_| {
            let session = match session_form::definition(&name(), &fields()) {
                Ok(session) => session,
                Err(message) => return error.set(message),
            };
            let path = format!("/v1/vms/{}/shell/added-sessions", encode(&vm));
            let body = serde_json::to_value(&session).ok();
            let csrf = csrf.clone();
            busy.set(true);
            error.set(String::new());
            spawn(async move {
                match request("POST", &path, body, &csrf).await {
                    Ok(_) => onlaunched.call(session.name),
                    Err(message) => error.set(message),
                }
                busy.set(false);
            });
        }
    };
    rsx! {
        Modal { title: "New session", onclose,
            div { class: "form-grid",
                label { class: "field", r#for: "shell-new-from", span { "Start from" }
                    select { id: "shell-new-from", value: "{source}",
                        onchange: {
                            let (terminal, added) = (terminal.clone(), added.clone());
                            move |event: FormEvent| {
                                fields.set(session_form::fields_from(&terminal, &added, &event.value()));
                                from.set(event.value());
                            }
                        },
                        for (value, label) in session_form::templates(&terminal, &added) {
                            option { value: "{value}", selected: value == source, "{label}" }
                        }
                    }
                }
                div {
                    label { class: "field", r#for: "shell-new-name", span { "Name" }
                        input { id: "shell-new-name", value: "{name}", required: true, autocomplete: "off",
                            oninput: move |event| name.set(event.value()) }
                    }
                    if let Some(problem) = &problem {
                        p { class: "notice error", role: "alert", "{problem}" }
                    } else {
                        p { class: "small muted", "{NAME_HINT}" }
                    }
                }
            }
            div { class: "shell-launch-options",
                button { r#type: "button", class: "link", "aria-expanded": "{expanded}",
                    "aria-controls": "shell-new-launch", onclick: move |_| expanded.toggle(),
                    Icon { name: if expanded() { "chevron-down" } else { "chevron-right" }, size: 12 }
                    " Launch options"
                }
                span { class: "small muted mono",
                    if expanded() {
                        if source.is_empty() { "from the default shell" } else { "from {source}" }
                    } else {
                        "{session_form::summary(&fields())}"
                    }
                }
            }
            if expanded() {
                LaunchOptions { fields, default_user }
            }
            Notice { message: error(), autoscroll: false }
            div { class: "actions end",
                button { r#type: "button", onclick: move |_| onclose.call(()), "Cancel" }
                button { r#type: "button", class: "primary", id: "shell-new-launch-button",
                    disabled: busy() || name().is_empty() || problem.is_some(),
                    onclick: launch, "Launch" }
            }
        }
    }
}

/// Program, one input per argument with remove buttons and "+ Argument", then cwd and user.
#[component]
fn LaunchOptions(fields: Signal<LaunchFields>, default_user: String) -> Element {
    let args = fields().args;
    rsx! {
        div { id: "shell-new-launch",
            label { class: "field", r#for: "shell-new-program", span { "Program" }
                input { id: "shell-new-program", class: "mono", value: "{fields().program}",
                    oninput: move |event| fields.write().program = event.value() }
            }
            div { class: "field", span { "Arguments" }
                for (index, arg) in args.iter().enumerate() {
                    div { key: "{index}", class: "shell-arg-row",
                        span { class: "small muted", "{index + 1}" }
                        input { id: "shell-new-arg-{index}", class: "mono", value: "{arg}", "aria-label": "Argument {index + 1}",
                            oninput: move |event| fields.write().args[index] = event.value() }
                        button { r#type: "button", class: "icon-button", "aria-label": "Remove argument {index + 1}",
                            onclick: move |_| { fields.write().args.remove(index); },
                            Icon { name: "close", size: 14 }
                        }
                    }
                }
                div { button { r#type: "button", onclick: move |_| fields.write().args.push(String::new()), "+ Argument" } }
            }
            div { class: "form-grid",
                label { class: "field", r#for: "shell-new-cwd", span { "Working directory" }
                    input { id: "shell-new-cwd", class: "mono", value: "{fields().cwd}", placeholder: "Default",
                        oninput: move |event| fields.write().cwd = event.value() }
                }
                label { class: "field", r#for: "shell-new-user", span { "User" }
                    input { id: "shell-new-user", value: "{fields().user}", placeholder: "Default user ({default_user})",
                        oninput: move |event| fields.write().user = event.value() }
                }
            }
        }
    }
}
