use crate::{Connection, ShellHandle, Tab, TabState, Target, Verb, tabs::tabs};
use dioxus::prelude::*;
use firemage_webui_component_controls::{
    CopyButton, CopySource, Icon, Notice, TerminalKeys, VmPreferences,
};
use firemage_webui_provider_api::text;
use firemage_webui_provider_auth::use_auth;
use firemage_wire::{ShellSession, ShellSessionDefinition, WebTerminal};
use serde_json::Value;

/// Session sub tabs, the status line, controls and the terminal of one running VM. `full` is
/// the full-screen view, which has no link to itself.
#[component]
pub fn Console(
    vm: Value,
    csrf: String,
    #[props(default)] initial: Option<Target>,
    #[props(default)] full: bool,
) -> Element {
    let id = text(&vm, "id");
    let user = text(&use_auth().session.read()["user"], "id");
    rsx! { SessionConsole { key: "{user}:{id}:{initial:?}", vm, csrf, initial, full,
    preferences: VmPreferences::new(&user, &id) } }
}

#[component]
fn SessionConsole(
    vm: Value,
    csrf: String,
    initial: Option<Target>,
    full: bool,
    preferences: VmPreferences,
) -> Element {
    let id = text(&vm, "id");
    let shell = use_hook(ShellHandle::default);
    let mut connection = use_signal(Connection::default);
    let mut selected = use_signal(|| {
        initial.clone().unwrap_or_else(|| {
            let saved = preferences.get("web-shell");
            Target::from_name(
                saved
                    .as_deref()
                    .filter(|name| firemage_guest_protocol::validate_session_name(name).is_ok()),
            )
        })
    });
    let mut refresh = use_signal(|| 0_u32);
    let mut error = use_signal(String::new);
    let mut mounted = use_signal(|| false);
    let mut opened = use_signal(|| false);
    let mut adding = use_signal(|| false);
    let listing = crate::listing::use_shell_list::<ShellSession>(&id, "sessions", refresh);
    let added =
        crate::listing::use_shell_list::<ShellSessionDefinition>(&id, "added-sessions", refresh);
    crate::listing::use_retry(listing, selected, refresh);
    let live = listing.read().clone();
    let list_error = live
        .as_ref()
        .and_then(|result| result.as_ref().err().cloned());
    let added_rows = added
        .read()
        .clone()
        .and_then(Result::ok)
        .unwrap_or_default();
    let terminal: Option<WebTerminal> =
        serde_json::from_value(vm["spec"]["web_terminal"].clone()).ok();
    let all = tabs(
        &vm["spec"],
        &added_rows,
        &live.and_then(Result::ok).unwrap_or_default(),
        &selected(),
    );
    use_drop({
        let shell = shell.clone();
        move || shell.dispose()
    });
    // Restore only listed sessions; explicit routes may still select a session to start.
    use_effect({
        let shell = shell.clone();
        let spec = vm["spec"].clone();
        let preferences = preferences.clone();
        let restore = initial.is_none();
        move || {
            let mut target = selected.peek().clone();
            let live = listing.read().clone();
            let added = added.read().clone();
            let is_listed = matches!(live, Some(Ok(_))) && added.is_some();
            if !mounted() || opened() || (target.is_persistent() && !is_listed) {
                return;
            }
            let live = live.and_then(Result::ok).unwrap_or_default();
            let added = added.and_then(Result::ok).unwrap_or_default();
            if restore
                && !tabs(&spec, &added, &live, &Target::Ephemeral)
                    .iter()
                    .any(|tab| tab.target == target)
            {
                target = Target::Ephemeral;
                selected.set(target.clone());
            }
            preferences.set("web-shell", target.name().unwrap_or_default());
            let tab = tabs(&spec, &added, &live, &target)
                .into_iter()
                .find(|tab| tab.target == target);
            if tab
                .as_ref()
                .is_some_and(|tab| tab.state == TabState::Starting)
            {
                return;
            }
            opened.set(true);
            if tab.is_some_and(|tab| tab.is_attachable()) {
                shell.connect(&target, true);
            }
        }
    });
    let select = {
        let shell = shell.clone();
        let preferences = preferences.clone();
        move |tab: Tab| {
            let is_new = selected() != tab.target;
            // Reselecting the open tab must not replace its shell.
            if !is_new && connection.peek().is_open() {
                return;
            }
            selected.set(tab.target.clone());
            preferences.set("web-shell", tab.target.name().unwrap_or_default());
            opened.set(tab.state != TabState::Starting);
            if tab.is_attachable() {
                shell.connect(&tab.target, is_new || tab.target.is_persistent());
            } else {
                shell.disconnect(true);
                connection.set(Connection::Idle);
            }
        }
    };
    let Some((ephemeral, sessions)) = all.split_last() else {
        return rsx! { Notice { message: "No shell session is available.".to_string() } };
    };
    let current = sessions
        .iter()
        .find(|tab| tab.target == selected())
        .unwrap_or(ephemeral)
        .clone();
    let ephemeral = ephemeral.clone();
    let (state, status) = connection().status(&current);
    let detail = match connection() {
        Connection::Failed(error) => error,
        _ => status.clone(),
    };
    let verb = connection().verb(&current);
    let container = format!("shell-{id}");
    let key_container = container.clone();
    rsx! {
        crate::header::Header { actions: rsx! {
            div { class: "actions shell-actions",
                span { class: "shell-status", role: "status", "data-state": state, title: detail, "{status}" }
                if !full {
                    Link { class: "icon-button", to: current.target.route(&id),
                        title: "Open Web Shell full screen", "aria-label": "Open Web Shell full screen",
                        Icon { name: "external", size: 16 }
                    }
                }
                CopyButton { source: CopySource::Terminal(container.clone()), label: "Copy output" }
                if let Some(verb) = verb {
                    button { class: "icon-button", r#type: "button",
                        title: "{verb.label()} Web Shell", "aria-label": "{verb.label()} Web Shell",
                        onclick: {
                            let shell = shell.clone();
                            let target = current.target.clone();
                            move |_| match verb {
                                Verb::Disconnect => shell.disconnect(false),
                                Verb::Detach => shell.detach(),
                                Verb::Reconnect => shell.connect(&target, false),
                                Verb::Reattach | Verb::Start => shell.connect(&target, true),
                            }
                        },
                        Icon { name: if verb.is_connect() { "plug" } else { "unplug" }, size: 16 }
                    }
                }
                if let (true, Some(name)) = (current.is_killable(), current.target.name()) {
                    crate::kill::Kill { key: "{name}", vm: id.clone(), name: name.to_owned(), csrf: csrf.clone(),
                        onkilled: move |_| { error.set(String::new()); refresh.with_mut(|count| *count += 1); },
                        onerror: move |message| error.set(message) }
                }
            }
        } }
        Notice { message: error() }
        crate::tab_bar::TabBar { vm: id.clone(), csrf: csrf.clone(), sessions: sessions.to_vec(),
            ephemeral: ephemeral.clone(), current: current.target.clone(),
            onselect: { let mut select = select.clone(); move |tab| select(tab) },
            onadd: move |_| adding.set(true),
            ondeleted: {
                let (mut select, ephemeral) = (select.clone(), ephemeral.clone());
                move |name: String| {
                    error.set(String::new());
                    refresh.with_mut(|count| *count += 1);
                    if selected() == Target::Session(name) { select(ephemeral.clone()); }
                }
            },
            onerror: move |message| error.set(message),
            summary: current.summary(),
            list_error,
        }
        if let (true, Some(terminal)) = (adding(), terminal) {
            crate::new_session::NewSession { vm: id.clone(), csrf: csrf.clone(), terminal, added: added_rows,
                onclose: move |_| adding.set(false),
                // The session exists once added; attaching starts it with its stored launch.
                onlaunched: {
                    let mut select = select.clone();
                    move |name: String| {
                        adding.set(false);
                        error.set(String::new());
                        refresh.with_mut(|count| *count += 1);
                        select(Tab::launched(name));
                    }
                },
            }
        }
        div { id: container.clone(), class: "web-shell-terminal", onmounted: {
            let shell = shell.clone();
            let id = id.clone();
            move |_| {
                shell.mount(&container, &id, &csrf, move |state, detail| {
                    // Refused input keeps the connection; an empty detail clears its notice.
                    if state == "refused" {
                        error.set(detail);
                        return;
                    }
                    let next = Connection::from_event(&state, &detail);
                    if !next.is_open() || next == Connection::Connected {
                        refresh.with_mut(|count| *count += 1);
                    }
                    connection.set(next);
                });
                mounted.set(true);
            }
        } }
        TerminalKeys { container: key_container }
    }
}
