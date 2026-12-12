use crate::{MountEditor, fields::source_label};
use dioxus::prelude::*;
use firemage_mount_types::VmMountStatus;
use firemage_webui_component_code::{CodeView, Syntax};
use firemage_webui_component_controls::{Notice, VmUpdateHint, is_vm_update_allowed};
use firemage_webui_provider_api::{encode, get, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
use firemage_wire::CatalogMount;
use serde_json::Value;

#[component]
pub fn Mounts(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut cached_progress = use_signal(|| None::<((Value, Value, Value), VmMountStatus)>);
    let mut editing = use_signal(|| false);
    let mut refresh = use_signal(|| 0u32);
    let pagination = firemage_webui_component_controls::use_pagination(vm["id"].to_string());
    let id = vm["id"].as_str().unwrap_or_default().to_owned();
    let diagnostics = use_resource(use_reactive((&id,), move |(id,)| {
        let _ = refresh();
        async move {
            serde_json::from_value::<Vec<firemage_mount_types::MountDiagnostics>>(
                get(&format!("/v1/vms/{}/mounts/diagnostics", encode(&id))).await?,
            )
            .map(|rows| (id, rows))
            .map_err(|error| error.to_string())
        }
    }));
    let mut retained_diagnostics =
        use_signal(|| None::<(String, Vec<firemage_mount_types::MountDiagnostics>)>);
    use_effect(move || {
        if let Some(Ok(rows)) = diagnostics.read().as_ref() {
            retained_diagnostics.set(Some(rows.clone()));
        }
    });
    let identity = (
        vm["id"].clone(),
        vm["state"].clone(),
        vm["spec_revision"].clone(),
    );
    let progress = use_resource(use_reactive((&identity,), move |(identity,)| {
        let _ = refresh();
        let id = identity.0.as_str().unwrap_or_default().to_owned();
        async move {
            let view: VmMountStatus = serde_json::from_value(
                get(&format!("/v1/vms/{}/mounts/status", encode(&id))).await?,
            )
            .map_err(|error| error.to_string())?;
            view.ensure_valid()?;
            Ok::<_, String>((identity, view))
        }
    }));
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(3000).await;
            if !progress.pending() && !diagnostics.pending() {
                refresh += 1;
            }
        }
    });
    use_effect(move || {
        if let Some(Ok((identity, view))) = progress.read().as_ref() {
            cached_progress.set(Some((identity.clone(), view.clone())));
        }
    });
    let progress_view = cached_progress
        .read()
        .as_ref()
        .filter(|(id, _)| id == &identity)
        .map(|(_, view)| view.clone());
    let status_unavailable = matches!(progress.read().as_ref(), Some(Err(_)));
    let mut fetch_errors = [
        progress
            .read()
            .as_ref()
            .and_then(|result| result.as_ref().err())
            .cloned(),
        diagnostics
            .read()
            .as_ref()
            .and_then(|result| result.as_ref().err())
            .cloned(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    fetch_errors.dedup();
    let fetch_error = (!fetch_errors.is_empty()).then(|| fetch_errors.join(" "));
    let updates = use_vm_updates(&vm);
    let status = updates
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let catalog = use_resource(|| async {
        serde_json::from_value::<Vec<CatalogMount>>(get("/v1/mounts").await?)
            .map_err(|error| error.to_string())
    });
    let rows = catalog
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let mounts = crate::from_spec(&vm["spec"]);
    let helper = serde_json::from_value::<firemage_wire::VmSpec>(vm["spec"].clone())
        .map(|spec| spec.guest_agent_path())
        .unwrap_or(firemage_wire::GUEST_AGENT_PATH);
    let commands = format!(
        "{helper} mounts status /workspace --json\n{helper} mounts wait /workspace --timeout 120"
    );
    let can_edit = is_vm_update_allowed(&vm, &status, "mounts")
        || is_vm_update_allowed(&vm, &status, "mounts.startup");
    rsx! {
        style { {crate::STYLE} }
        section { class: "vm-attached-files",
            div { class: "heading compact vm-tab-heading", h3 { "Mounts" }
                if auth.is_admin() { button { disabled: !can_edit, onclick: move |_|editing.set(true), "Configure mounts" } }
            }
            VmUpdateHint { vm: vm.clone(), status, field: "mounts" }
            p { class: "small muted", "Background mounts sync after boot. Required mounts can wait before userdata and workload start. Changing startup applies on the next boot." }
            if let Some(Err(error)) = updates.read().as_ref() { Notice { message: error.clone() } }
            if let Some(Err(error)) = catalog.read().as_ref() { Notice { message: error.clone() } }
            if mounts.is_empty() { p { "No mounts attached." } }
            else {
                div { class: "table-scroll", table { class: "compact-table mount-table",
                    thead { tr { th { "Mount" } th { "Source" } th { "Destination" } th { "Last sync" } th { "Status" } th { "aria-label": "Details" } } }
                    tbody { for mount in pagination.slice(&mounts).iter().cloned() {
                        crate::row::MountRow { key: "{mount.mount_id}",
                            vm_id: id.clone(),
                            name: rows.iter().find(|row|row.id == mount.mount_id).map(|row|row.definition.name.clone()).unwrap_or_else(|| "Unavailable mount".into()),
                            source: rows.iter().find(|row|row.id == mount.mount_id).map(|row|source_label(&row.definition.source)).unwrap_or_default(),
                            conflict: rows.iter().find(|row|row.id == mount.mount_id).map(|row| if row.definition.conflict_policy == firemage_mount_types::ConflictPolicy::HostWins { "Host" } else { "VM" }).unwrap_or("Unknown"),
                            diagnostics: retained_diagnostics.read().as_ref().filter(|(vm,_)|vm == &id).and_then(|(_,rows)|rows.iter().find(|value| value.mount_id == mount.mount_id)).cloned(),
                            fetch_error: fetch_error.clone(), status_unavailable,
                            mount, view: progress_view.clone(), retry_disabled: status_unavailable || progress_view.as_ref().is_none_or(|view| view.availability != firemage_mount_types::MountStatusAvailability::Current) || vm["state"] != "running" || firemage_webui_component_controls::is_vm_shutting_down(&vm) || !updates.read().as_ref().and_then(|r|r.as_ref().ok()).is_some_and(|value|value["operation"].is_null()),
                            onchanged: move |_| refresh += 1,
                        }
                    } }
                } }
                firemage_webui_component_controls::Pager { pagination, total: mounts.len(), label: "Mount pages" }
            }
            p { class: "small muted", "Host-wins can replace guest edits. Live data changes pause the workload; detaching keeps files on both sides." }
            div { class: "heading compact vm-tab-heading", h3 { "Inside the guest" } }
            CodeView { id: "mount-guest-commands", syntax: Syntax::Shell, source: commands }
            p { class: "small muted", "Wait checks initial completion for this run and binding. Later disconnects remain visible in status." }
        }
        if editing() { MountEditor { vm: vm.clone(), onclose: move |_|editing.set(false), onsaved: move |_|{editing.set(false);onchanged.call(());} } }
    }
}
