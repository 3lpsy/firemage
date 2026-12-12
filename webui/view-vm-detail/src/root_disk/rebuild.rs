use dioxus::prelude::*;
use firemage_webui_component_controls::{Field, Modal, Notice, is_vm_stopped};
use firemage_webui_provider_api::{encode, request_status, text, use_vm_edit_source};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub(super) fn RebuildRootDisk(
    vm: Value,
    observing: bool,
    onclose: EventHandler<()>,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let source = use_vm_edit_source(&vm);
    let image = use_signal(|| text(&source["spec"]["rootfs"], "image"));
    let mut acknowledged = use_signal(|| false);
    let mut start = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut submitted = use_signal(|| observing);
    let mut error = use_signal(String::new);
    let mut result = use_signal(|| None::<Value>);
    let baseline = use_signal(|| vm["maintenance_operation"]["id"].clone());
    let job = source["spec"]["kind"] == "job";
    let title = if observing && vm["maintenance_operation"]["kind"] == "restart" {
        "Guest helper restart"
    } else if job {
        "Refresh base image"
    } else {
        "Rebuild root disk"
    };
    let rootfs = super::form::rebuilt_rootfs(&source["spec"], &image());
    let active = super::form::is_maintenance_active(&vm);
    let valid = auth.is_admin()
        && is_vm_stopped(&vm)
        && !active
        && rootfs.is_ok()
        && (job || acknowledged());
    let operation = result
        .read()
        .as_ref()
        .map(|vm| vm["maintenance_operation"].clone())
        .or_else(|| {
            (observing || vm["maintenance_operation"]["id"] != baseline())
                .then(|| vm["maintenance_operation"].clone())
        })
        .unwrap_or_else(|| json!({"phase":"pending"}));
    let name = text(&source["spec"], "name");
    let route = source["spec"]["rootfs"]["connection"]["route"]["mode"]
        .as_str()
        .unwrap_or("direct")
        .to_owned();
    rsx! {
        Modal { title, onclose,
            p { class: "small muted", "{name} · " if job { "Job" } else { "Persistent" } }
            if submitted() {
                super::progress::MaintenanceProgress { operation }
                Notice { message: error() }
                p { class: "small muted", "You can close this view. An accepted operation continues on the server." }
                div { class: "actions end", button { onclick: move |_| onclose.call(()), "Close" } }
            } else {
                form { onsubmit: move |event| {
                    event.prevent_default();
                    if busy() || !valid { return; }
                    let rootfs = match super::form::rebuilt_rootfs(&source["spec"], &image()) {
                        Ok(rootfs) => rootfs,
                        Err(message) => { error.set(message); return; }
                    };
                    let path = format!("/v1/vms/{}/actions", encode(&text(&source, "id")));
                    let revision = text(&source, "spec_revision");
                    let csrf = auth.csrf();
                    let session = auth.session_revision();
                    let body = json!({"action":"rebuild", "rootfs":rootfs, "start":!job && start()});
                    busy.set(true); submitted.set(true); error.set(String::new());
                    spawn(async move {
                        let response = request_status("POST", &path, Some(body), &csrf, Some(&revision)).await;
                        if auth.session_revision() != session { return; }
                        match response {
                            Ok(vm) => result.set(Some(vm)),
                            Err(failure) => {
                                if failure.status != 0 { submitted.set(false); }
                                error.set(failure.to_string());
                            }
                        }
                        busy.set(false); onchanged.call(());
                    });
                },
                    Field { label: "OCI image", id: "root-disk-image", value: image, required: true, disabled: busy() }
                    p { class: "small muted", "Keep this reference to repull the same tag, or enter another tag or digest." }
                    p { class: "small muted", "Registry access: keep current. Connection: {route}." }
                    div { class: "root-rebuild-impact",
                        h3 { "What changes" }
                        dl { class: "key-values",
                            if job {
                                dt { "Prepared base" } dd { "Replaced with the pulled image" }
                                dt { "Existing runs" } dd { class: "root-rebuild-kept", "Disks, logs and history kept" }
                                dt { "Next run" } dd { "Starts from the refreshed base" }
                            } else {
                                dt { "Root disk" } dd { class: "error", "Replaced. All files and changes on it are lost." }
                                dt { "Volumes and drives" } dd { class: "root-rebuild-kept", "Kept with their existing data" }
                                dt { "VM configuration" } dd { "Kept, with the selected image" }
                            }
                        }
                    }
                    if job {
                        p { class: "small", "The Job stays stopped. Use Start when you want to run it." }
                    } else {
                        label { class: "root-rebuild-check",
                            input { id: "root-rebuild-acknowledge", r#type: "checkbox", checked: acknowledged(), onchange: move |event| acknowledged.set(event.checked()) }
                            "I understand all data on the root disk will be lost."
                        }
                        label { class: "root-rebuild-check",
                            input { id: "root-rebuild-start", r#type: "checkbox", checked: start(), onchange: move |event| start.set(event.checked()) }
                            "Start this VM after rebuilding"
                        }
                    }
                    if !image().trim().is_empty() && let Err(message) = &rootfs {
                        p { class: "root-image-error small", "{message}" }
                    }
                    if !is_vm_stopped(&vm) { p { "Stop the VM before updating its image." } }
                    Notice { message: error() }
                    div { class: "root-rebuild-footer",
                        p { class: "small muted", "Checks the registry and reuses cached layers." }
                        div { class: "actions end",
                            button { r#type: "button", onclick: move |_| onclose.call(()), "Cancel" }
                            button { r#type: "submit", class: if job { "primary" } else { "danger" }, disabled: busy() || !valid, "{title}" }
                        }
                    }
                }
            }
        }
    }
}
