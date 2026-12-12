use firemage_wire::{NetworkEventList, NetworkSummary, Vm};
use serde_json::json;

use crate::data::{
    DEMO_JOB_ID, DEMO_RUN_LATEST_ID, DEMO_RUN_OLDER_ID, DEMO_VM_ID, demo_firecracker_log,
    demo_guest_directory, demo_job_runs, demo_serial_log, demo_service_events,
    demo_terminal_status, demo_vm_attachments, demo_vm_config_export, demo_vm_egress,
    demo_vm_hardware, demo_vm_identity_bindings, demo_vm_launch_plan, demo_vm_log_summary,
    demo_vm_logs, demo_vm_mount_diagnostics, demo_vm_mount_status, demo_vm_network_events,
    demo_vm_network_summary, demo_vm_update_status, demo_vm_volumes,
};
use crate::schema::{Route, SseEvent};

pub fn push_vm_routes(
    routes: &mut Vec<Route>,
    vm: &Vm,
    is_job: bool,
) -> Result<(), serde_json::Error> {
    let id = &vm.id;
    routes.push(Route::get_ok(format!("/v1/vms/{id}"), vm)?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/update-status"),
        &demo_vm_update_status(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/config"),
        &demo_vm_config_export(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/launch-plan"),
        &demo_vm_launch_plan(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/attachments"),
        &demo_vm_attachments(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/volumes"),
        &demo_vm_volumes(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/egress"),
        &demo_vm_egress(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/mounts/status"),
        &demo_vm_mount_status(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/mounts/diagnostics"),
        &demo_vm_mount_diagnostics(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/services/events"),
        &demo_service_events(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/hardware"),
        &demo_vm_hardware(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/identities"),
        &demo_vm_identity_bindings(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/directory"),
        &demo_guest_directory(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/terminal"),
        &demo_terminal_status(),
    )?);
    if is_job {
        routes.push(Route::get_ok(
            format!("/v1/vms/{id}/network"),
            &NetworkEventList::default(),
        )?);
        routes.push(Route::get_ok(
            format!("/v1/vms/{id}/network/summary"),
            &NetworkSummary::default(),
        )?);
    } else {
        routes.push(Route::get_ok(
            format!("/v1/vms/{id}/network"),
            &demo_vm_network_events(),
        )?);
        routes.push(Route::get_ok(
            format!("/v1/vms/{id}/network/summary"),
            &demo_vm_network_summary(),
        )?);
    }
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/logs?stream=serial"),
        &demo_serial_log(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/logs?stream=firecracker"),
        &demo_firecracker_log(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/logs"),
        &demo_serial_log(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/vm-logs"),
        &demo_vm_logs(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{id}/vm-logs/summary"),
        &demo_vm_log_summary(),
    )?);
    if is_job {
        let runs = demo_job_runs();
        if let Some(latest) = runs.runs.first() {
            routes.push(Route::get_ok(
                format!("/v1/vms/{id}/runs/{DEMO_RUN_LATEST_ID}"),
                latest,
            )?);
        }
        if let Some(older) = runs.runs.get(1) {
            routes.push(Route::get_ok(
                format!("/v1/vms/{id}/runs/{DEMO_RUN_OLDER_ID}"),
                older,
            )?);
        }
        routes.push(Route::get_ok(format!("/v1/vms/{id}/runs"), &runs)?);
    } else {
        routes.push(Route::get_ok(
            format!("/v1/vms/{id}/runs"),
            &json!({ "runs": [] }),
        )?);
    }
    Ok(())
}

pub fn populated_sse() -> Vec<SseEvent> {
    vec![
        SseEvent {
            path: format!("/v1/vms/{DEMO_VM_ID}/vm-logs/stream"),
            event: "keepalive".to_owned(),
            data: json!({}),
            delay_ms: 0,
        },
        SseEvent {
            path: format!("/v1/vms/{DEMO_JOB_ID}/vm-logs/stream"),
            event: "keepalive".to_owned(),
            data: json!({}),
            delay_ms: 0,
        },
    ]
}
