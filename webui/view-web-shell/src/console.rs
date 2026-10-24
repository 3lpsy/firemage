use crate::{Connection, ShellHandle, Tab, TabState, Target, Verb, tabs::tabs};
use dioxus::prelude::*;
use firemage_webui_component_controls::{
    CopyButton, CopySource, Icon, Notice, TerminalKeys, VmPreferences,
};
use firemage_webui_provider_api::{encode, get, text};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::ShellSession;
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
    let list_path = format!("/v1/vms/{}/shell/sessions", encode(&id));
    let listing = use_resource(move || {
        let _ = refresh();
        let path = list_path.clone();
        async move {
            let value = get(&path).await?;
            serde_json::from_value::<Vec<ShellSession>>(value).map_err(|error| error.to_string())
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(2000).await;
            if listing.pending() {
                continue;
            }
            let retry = match listing.peek().as_ref() {
                Some(Ok(sessions)) => {
                    *selected.peek() == Target::Main
                        && !sessions.iter().any(|session| session.name == "main")
                }
                _ => true,
            };
            if retry {
                refresh += 1;
            }
        }
    });
    let live = listing.read().clone();
    let list_error = live
        .as_ref()
        .and_then(|result| result.as_ref().err().cloned());
    let all = tabs(
        &vm["spec"],
        &live.and_then(Result::ok).unwrap_or_default(),
        &selected(),
    );
    let current = all
        .iter()
        .find(|tab| tab.target == selected())
        .or(all.last())
        .cloned()
        .expect("the ephemeral tab is always listed");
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
            if !mounted() || opened() || (target.is_persistent() && !matches!(live, Some(Ok(_)))) {
                return;
            }
            let live = live.and_then(Result::ok).unwrap_or_default();
            if restore
                && !tabs(&spec, &live, &Target::Ephemeral)
                    .iter()
                    .any(|tab| tab.target == target)
            {
                target = Target::Ephemeral;
                selected.set(target.clone());
            }
            preferences.set("web-shell", target.name().unwrap_or_default());
            let tab = tabs(&spec, &live, &target)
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
    let (state, status) = connection().status(&current);
    let detail = match connection() {
        Connection::Failed(error) => error,
        _ => status.clone(),
    };
    let verb = connection().verb(&current);
    let container = format!("shell-{id}");
    let key_container = container.clone();
    let (sessions, ephemeral) = all.split_at(all.len() - 1);
    let ephemeral = ephemeral[0].clone();
    rsx! {
        crate::header::Header { actions: rsx! {
            div { class: "actions shell-actions",
                span { class: "shell-status", role: "status", "data-state": state, title: detail, "{status}" }
                if !full {
                    a { class: "icon-button", href: current.target.route(&id),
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
        if !sessions.is_empty() {
            div { class: "sub-tab-bar shell-tabs", role: "tablist", "aria-label": "Shell sessions",
                div { class: "tabs",
                    for tab in sessions.iter().cloned() {
                        button { r#type: "button", role: "tab",
                            class: if tab.target == current.target { "active" } else { "" },
                            "aria-selected": tab.target == current.target,
                            onclick: { let mut select = select.clone(); move |_| select(tab.clone()) },
                            "{tab.label}"
                        }
                    }
                }
                div { class: "tabs",
                    button { r#type: "button", role: "tab",
                        class: if ephemeral.target == current.target { "active" } else { "" },
                        "aria-selected": ephemeral.target == current.target,
                        onclick: { let mut select = select.clone(); move |_| select(ephemeral.clone()) },
                        "{ephemeral.label}"
                    }
                }
            }
            p { class: "small muted shell-summary", "{current.summary()}" }
            if let Some(error) = list_error {
                p { class: "small muted", "Session list unavailable: {error}" }
            }
        }
        div { id: container.clone(), class: "web-shell-terminal", onmounted: {
            let shell = shell.clone();
            let id = id.clone();
            move |_| {
                shell.mount(&container, &id, &csrf, move |state, detail| {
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
