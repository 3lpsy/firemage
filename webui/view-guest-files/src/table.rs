use crate::state::{Crumb, Directory, visible_name};
use dioxus::prelude::*;
use firemage_webui_component_controls::{
    CopyButton, CopySource, Icon, Pager, size, use_pagination,
};
use firemage_webui_provider_api::encode;

#[component]
pub fn Entries(
    id: String,
    directory: Directory,
    path: Vec<Crumb>,
    navigate: EventHandler<Vec<Crumb>>,
    /// Empty or `&run=<id>`, appended to download URLs.
    #[props(default)]
    scope: String,
) -> Element {
    let pagination = use_pagination(format!(
        "{id}:{scope}:{}",
        path.iter()
            .map(|part| part.inode.to_string())
            .collect::<Vec<_>>()
            .join("/")
    ));
    rsx! {
        p { class: "muted small guest-entry-count", "{directory.entries.len()} entries" }
        div { class: "guest-file-table-wrap",
            table { class: "guest-file-table",
                thead { tr { th { "Name" } th { "Size" } th { "Owner" } th { "Mode" } th { "" } } }
                tbody {
                    for entry in pagination.slice(&directory.entries) {
                        tr { key: "{entry.inode}-{entry.name}",
                            // Names stay on one line and clip with an ellipsis; the title carries the full name.
                            td { class: "guest-entry-name", title: visible_name(&entry.name),
                                if entry.kind == "directory" {
                                    a { class: "guest-folder-link", href: format!("#vms/{}", encode(&id)),
                                        onclick: { let mut target = path.clone(); target.push(Crumb { inode: entry.inode, name: entry.name.clone() }); move |event| { if event.modifiers().is_empty() { event.prevent_default(); navigate.call(target.clone()); } } },
                                        span { class: "guest-folder-icon", "aria-hidden": "true" }
                                        span { class: "guest-entry-label", "{visible_name(&entry.name)}" }
                                    }
                                } else {
                                    span { class: "guest-file-name",
                                        Icon { name: "assets", size: 16 }
                                        span { class: "guest-entry-label", "{visible_name(&entry.name)}" }
                                    }
                                }
                            }
                            td { if let Some(bytes) = entry.size_bytes { "{size(bytes)}" } else { "{entry.kind}" } }
                            td { "{entry.uid}:{entry.gid}" }
                            td { class: "mono", "{entry.mode:04o}" }
                            td {
                                if entry.kind == "file" && entry.size_bytes.is_some_and(|bytes| bytes <= directory.max_file_bytes) {
                                    div { class: "actions",
                                        a { class: "button quiet icon-button", title: "Download file", "aria-label": format!("Download {}", visible_name(&entry.name)), href: format!("/v1/vms/{}/files/download?inode={}&filename={}{scope}", encode(&id), entry.inode, encode(&entry.name)), download: visible_name(&entry.name), Icon { name: "download" } }
                                        CopyButton { source: CopySource::File(format!("/v1/vms/{}/files/download?inode={}&filename={}{scope}", encode(&id), entry.inode, encode(&entry.name))), label: format!("Copy contents of {}", visible_name(&entry.name)) }
                                    }
                                } else if entry.kind == "file" {
                                    span { class: "muted small", title: format!("Download limit: {}", size(directory.max_file_bytes)), if entry.size_bytes.is_some() { "Exceeds download limit" } else { "Size unavailable" } }
                                } else if entry.kind != "directory" {
                                    span { class: "muted small", "{entry.kind}" }
                                }
                            }
                        }
                    }
                }
            }
        }
        Pager { pagination, total: directory.entries.len(), label: "Directory pages" }
        if directory.entries.is_empty() { p { class: "muted", "This directory is empty." } }
    }
}
