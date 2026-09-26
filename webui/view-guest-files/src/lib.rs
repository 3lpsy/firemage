mod state;
mod table;
mod tree;

use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Notice};
use firemage_webui_provider_api::encode;
use serde_json::Value;
use state::{BrowserState, Crumb, load, visible_name};

/// Root disk browser. For a Job pass the run to read (`run`) and its state; the disk opens
/// once the run has finished. A Persistent VM must be stopped.
#[component]
pub fn GuestFiles(
    vm: Value,
    #[props(default)] run: Option<String>,
    #[props(default)] run_state: Option<String>,
) -> Element {
    let id = vm["id"].as_str().unwrap_or_default().to_owned();
    match &run {
        Some(_) if !matches!(run_state.as_deref(), Some("stopped" | "failed")) => {
            return rsx! { p { class: "muted", "Files become available when the run finishes." } };
        }
        None if vm["state"].as_str() != Some("stopped") => {
            return rsx! { p { class: "muted", "Stop the VM to browse and download files from its root disk." } };
        }
        _ => {}
    }
    let scope = run
        .as_deref()
        .map(|run| format!("&run={}", encode(run)))
        .unwrap_or_default();
    rsx! { Browser { key: "files-{id}-{run:?}", id, scope } }
}

#[component]
fn Browser(id: String, scope: String) -> Element {
    let mut state = use_signal(BrowserState::default);
    let mut tree_open = use_signal(|| false);
    let initial_id = id.clone();
    let initial_scope = scope.clone();
    use_future(move || load(initial_id.clone(), initial_scope.clone(), 2, state));
    let navigate_id = id.clone();
    let navigate_scope = scope.clone();
    let navigate = EventHandler::new(move |path: Vec<Crumb>| {
        let inode = path.last().map_or(2, |crumb| crumb.inode);
        {
            let mut current = state.write();
            current
                .expanded
                .extend(path.iter().map(|crumb| crumb.inode));
            current.path = path;
        }
        spawn(load(
            navigate_id.clone(),
            navigate_scope.clone(),
            inode,
            state,
        ));
    });
    let (path, inode, directory, error, loading) = {
        let current = state.read();
        let inode = current.path.last().map_or(2, |crumb| crumb.inode);
        (
            current.path.clone(),
            inode,
            current.directories.get(&inode).cloned(),
            current.errors.get(&inode).cloned(),
            current.loading.contains(&inode),
        )
    };
    let refresh_id = id.clone();
    let refresh_scope = scope.clone();
    rsx! {
        style { {include_str!("style.css")} }
        div { class: "guest-files",
            div { class: "heading compact vm-tab-heading",
                h3 { "Files" }
                div { class: "actions",
                    button { class: "guest-tree-toggle", onclick: move |_| tree_open.toggle(), "Directories" }
                    button {
                        class: "icon-button", title: "Refresh files", "aria-label": "Refresh files",
                        disabled: loading,
                        onclick: move |_| {
                            state.write().directories.remove(&inode);
                            state.write().errors.remove(&inode);
                            spawn(load(refresh_id.clone(), refresh_scope.clone(), inode, state));
                        }, Icon { name: "refresh" }
                    }
                }
            }
            div { class: if tree_open() { "guest-files-layout tree-open" } else { "guest-files-layout" },
                nav { class: "guest-directory-tree", "aria-label": "Guest directories",
                    h4 { "Root disk" }
                    tree::Folder { node: Crumb { inode: 2, name: "/".into() }, parents: vec![], state, navigate }
                }
                div { class: "guest-files-main",
                    nav { class: "guest-file-breadcrumbs", "aria-label": "Guest file path",
                        for (index, crumb) in path.iter().enumerate() {
                            if index > 1 { span { " / " } }
                            if index + 1 == path.len() {
                                span { "aria-current": "page", "{visible_name(&crumb.name)}" }
                            } else {
                                a {
                                    href: format!("#vms/{}", firemage_webui_provider_api::encode(&id)),
                                    onclick: { let path = path[..=index].to_vec(); move |event| { if event.modifiers().is_empty() { event.prevent_default(); navigate.call(path.clone()); } } },
                                    "{visible_name(&crumb.name)}"
                                }
                            }
                        }
                    }
                    if let Some(error) = error { Notice { message: error } }
                    if let Some(directory) = directory {
                        table::Entries { id, directory, path: path, navigate, scope: scope.clone() }
                    } else if loading {
                        p { class: "muted", role: "status", "Loading directory…" }
                    }
                    p { class: "muted small guest-files-note", if scope.is_empty() { "Browse and download files while the VM is stopped." } else { "Browse and download files written by this run." } }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
