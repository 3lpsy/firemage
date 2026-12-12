use crate::{Tab, Target};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Icon};
use firemage_webui_provider_api::{encode, request};

/// Session sub tabs: named sessions, the `+` that opens New session, then the ephemeral shell,
/// and the status line. Added sessions carry an `x` that deletes them after confirmation.
#[component]
pub fn TabBar(
    vm: String,
    csrf: String,
    sessions: Vec<Tab>,
    ephemeral: Tab,
    current: Target,
    onselect: EventHandler<Tab>,
    onadd: EventHandler<()>,
    ondeleted: EventHandler<String>,
    onerror: EventHandler<String>,
    /// The line under the tabs: name, user, state, program and where it runs.
    summary: String,
    list_error: Option<String>,
) -> Element {
    let mut deleting = use_signal(|| None::<String>);
    let tab = |tab: Tab| {
        let active = tab.target == current;
        rsx! {
            button { r#type: "button", role: "tab", class: if active { "active" } else { "" },
                "aria-selected": active, onclick: move |_| onselect.call(tab.clone()), "{tab.label}" }
        }
    };
    rsx! {
        div { class: "sub-tab-bar shell-tabs", role: "tablist", "aria-label": "Shell sessions",
            div { class: "tabs",
                for session in sessions.iter().cloned() {
                    span { key: "{session.label}", class: "shell-tab",
                        {tab(session.clone())}
                        if let (true, Some(name)) = (session.added, session.target.name()) {
                            button { r#type: "button", class: "shell-tab-delete",
                                title: "Delete session {name}", "aria-label": "Delete session {name}",
                                onclick: { let name = name.to_owned(); move |_| deleting.set(Some(name.clone())) },
                                Icon { name: "close", size: 12 }
                            }
                        }
                    }
                }
                button { r#type: "button", class: "shell-tab-add", title: "New session",
                    "aria-label": "New session", onclick: move |_| onadd.call(()),
                    Icon { name: "plus", size: 14 }
                }
            }
            div { class: "tabs", {tab(ephemeral)} }
        }
        p { class: "small muted shell-summary", "{summary}" }
        if let Some(error) = list_error {
            p { class: "small muted", "Session list unavailable: {error}" }
        }
        if let Some(name) = deleting() {
            Confirm {
                title: "Delete session {name}?",
                description: "Its process is killed and the session is removed from this VM.",
                label: "Delete session",
                onclose: move |_| deleting.set(None),
                onconfirm: move |_| {
                    deleting.set(None);
                    let path = format!(
                        "/v1/vms/{}/shell/added-sessions/{}",
                        encode(&vm),
                        encode(&name)
                    );
                    let (csrf, name) = (csrf.clone(), name.clone());
                    spawn(async move {
                        match request("DELETE", &path, None, &csrf).await {
                            Ok(_) => ondeleted.call(name),
                            Err(error) => onerror.call(error),
                        }
                    });
                },
            }
        }
    }
}
