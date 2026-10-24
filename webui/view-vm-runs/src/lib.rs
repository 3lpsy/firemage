//! History tab of a Job VM: every run with state, exit code and disk usage, multi-select delete.
mod delete;
mod disk_usage;
mod overrides;
mod retention;
mod selection;
mod table;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Info, Notice};
use firemage_webui_provider_api::{encode, get, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;
use std::collections::BTreeSet;

#[component]
pub fn RunHistory(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let id = text(&vm, "id");
    let policy = retention::policy_text(&vm["spec"]);
    let mut refresh = use_signal(|| 0u32);
    let mut selected = use_signal(BTreeSet::<String>::new);
    // Runs the open delete dialog targets; a per-row delete leaves the multi-selection alone.
    let mut pending = use_signal(Vec::<String>::new);
    let mut deleting = use_signal(|| false);
    let mut error = use_signal(String::new);
    let runs = use_resource({
        let id = id.clone();
        move || {
            let _ = refresh();
            let path = format!("/v1/vms/{}/runs", encode(&id));
            async move { get(&path).await }
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !runs.pending() {
                refresh += 1;
            }
        }
    });
    let rows = runs
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(|value| value["runs"].as_array())
        .cloned()
        .unwrap_or_default();
    // Runs that disappeared (deleted elsewhere) drop out of the selection.
    let deletable: Vec<String> = rows
        .iter()
        .filter(|run| selection::is_deletable(run))
        .map(|run| text(run, "id"))
        .collect();
    let chosen: Vec<String> = selected()
        .into_iter()
        .filter(|run| deletable.contains(run))
        .collect();
    let summary = if chosen.is_empty() {
        "Select runs to delete them together.".to_owned()
    } else {
        format!("{} selected", chosen.len())
    };
    rsx! {
        style { {include_str!("style.css")} }
        section { class: "run-history",
            div { class: "heading compact vm-tab-heading",
                h3 { "History" }
                div { class: "actions",
                    Info { title: "Run history",
                        p { "Every start of a Job boots a fresh clone of the base disk. Each run keeps that disk, its serial output, Firecracker logs, status and guest exit code until you delete it or Keep latest runs removes it." }
                        p { "Select a run to read its files and logs. Deleting a run removes its disk and logs; the VM definition and base disk stay." }
                    }
                    button { class: "icon-button", title: "Refresh runs", "aria-label": "Refresh runs", onclick: move |_| refresh += 1, Icon { name: "refresh", size: 16 } }
                }
            }
            if let Some(policy) = policy { p { class: "muted small", "{policy}" } }
            Notice { message: error() }
            if auth.is_admin() && !rows.is_empty() {
                div { class: "history-bar",
                    span { "{summary}" }
                    div { class: "actions",
                        button { disabled: chosen.is_empty(), onclick: move |_| selected.set(BTreeSet::new()), "Clear" }
                        button { class: "danger subtle", disabled: chosen.is_empty(), onclick: {
                            let chosen = chosen.clone();
                            move |_| if !chosen.is_empty() { pending.set(chosen.clone()); deleting.set(true); }
                        }, "Delete selected" }
                    }
                }
            }
            match runs.read().as_ref() {
                Some(Ok(_)) if rows.is_empty() => rsx! { p { class: "muted small", "No runs yet. Start the Job to create its first run." } },
                Some(Ok(_)) => rsx! {
                    table::Runs { id: id.clone(), runs: rows.clone(), deletable: deletable.clone(), selected, admin: auth.is_admin(),
                        ondelete: move |run: String| { pending.set(vec![run]); deleting.set(true); } }
                },
                Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                None => rsx! { p { role: "status", class: "muted", "Loading runs…" } },
            }
            if deleting() && !pending().is_empty() {
                delete::DeleteRuns { id: id.clone(), ids: pending(),
                    onclose: move |_| deleting.set(false),
                    ondone: move |result: Result<(), String>| {
                        deleting.set(false);
                        match result {
                            Ok(()) => { selected.write().retain(|run| !pending().contains(run)); error.set(String::new()); }
                            Err(message) => error.set(message),
                        }
                        refresh += 1;
                        onchanged.call(());
                    } }
            }
        }
    }
}

#[cfg(test)]
mod tests;
