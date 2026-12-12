use dioxus::prelude::*;
use firemage_webui_component_controls::{
    Confirm, IconButton, Notice, Pager, SectionHeading, is_vm_stopped, size, use_pagination,
};
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::VolumeView;
use serde_json::Value;

pub(crate) async fn fetch(id: &str) -> Result<Vec<VolumeView>, String> {
    let rows = get(&format!("/v1/vms/{}/volumes", encode(id))).await?;
    serde_json::from_value(rows).map_err(|error| error.to_string())
}

/// Storage → Volumes: each declared volume with its disk. Jobs get a note, since only
/// Persistent VMs have volumes.
#[component]
pub fn Volumes(
    vm: Value,
    is_job: bool,
    onedit: EventHandler<()>,
    onchanged: EventHandler<()>,
) -> Element {
    if is_job {
        return rsx! {
            section { class: "vm-attached-files",
                div { class: "heading compact vm-tab-heading", h3 { "Volumes" } }
                p { class: "muted", "Volumes are for Persistent VMs." }
            }
        };
    }
    rsx! { VolumeTable { vm, onedit, onchanged } }
}

#[component]
fn VolumeTable(vm: Value, onedit: EventHandler<()>, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let id = text(&vm, "id");
    let pagination = use_pagination(id.clone());
    // Defined, stopped or failed: the states the server's `delete_volume` accepts.
    let stopped = is_vm_stopped(&vm);
    let mut deleting = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut rows = use_resource(use_reactive((&vm,), |(vm,)| async move {
        fetch(&text(&vm, "id")).await
    }));
    rsx! {
        section { class: "vm-attached-files",
            SectionHeading { title: "Volumes",
                help: rsx! {
                    p { "Private ext4 disks kept across root disk rebuilds. A missing disk is created empty on the next start. Stop the VM to delete a disk." }
                },
                IconButton { icon: "refresh", label: "Refresh volumes", onclick: move |_| rows.restart() }
                if auth.is_admin() { button { disabled: !stopped, onclick: move |_| onedit.call(()), "Edit volumes" } }
            }
            Notice { message: error() }
            match rows.read().as_ref() {
                Some(Ok(volumes)) if volumes.is_empty() => rsx! { p { "No volumes." } },
                Some(Ok(volumes)) => rsx! {
                    div { class: "table-scroll",
                        table { class: "compact-table", thead { tr { th { "Name" } th { "Guest path" } th { "Size" } th { "Allocated" } th {} } }
                            tbody { for volume in pagination.slice(volumes).iter().cloned() {
                                tr { td { class: "mono", "{volume.name}" } td { class: "mono small", "{volume.guest_path}" }
                                    td { {size(volume.size_mib.saturating_mul(1 << 20))} }
                                    td { match &volume.disk { Some(disk) => rsx! { {size(disk.allocated_bytes)} }, None => rsx! { span { class: "muted", "Created on next start" } } } }
                                    td { if auth.is_admin() && volume.disk.is_some() {
                                        button { class: "danger subtle", disabled: !stopped || busy(), title: if stopped { "" } else { "Stop the VM to delete its disk" },
                                            onclick: { let name = volume.name.clone(); move |_| deleting.set(Some(name.clone())) }, "Delete disk" }
                                    } }
                                }
                            } }
                        }
                        Pager { pagination, total: volumes.len(), label: "Volume pages" }
                    }
                },
                Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                None => rsx! { p { "Loading volumes…" } },
            }
        }
        if let Some(name) = deleting() {
            Confirm { title: "Delete volume disk?", label: "Delete disk",
                description: format!("Delete the disk of volume {name}? Its data is lost. The volume stays defined, so the next start creates it empty."),
                onclose: move |_| deleting.set(None),
                onconfirm: move |_| {
                    let path = format!("/v1/vms/{}/volumes/{}", encode(&id), encode(&name));
                    deleting.set(None); busy.set(true); error.set(String::new());
                    spawn(async move {
                        match request("DELETE", &path, None, &auth.csrf()).await {
                            Ok(_) => { rows.restart(); onchanged.call(()); }
                            Err(message) => error.set(message),
                        }
                        busy.set(false);
                    });
                }
            }
        }
    }
}
