use serde_json::json;

use super::populated::populated_routes;
use crate::data::{
    DEMO_ASSET_ID, DEMO_VM_ID, demo_shell_added_sessions, demo_shell_sessions, readonly_config,
    stopped_job_vm, stopped_persistent_vm, vm_page_from, web_shell_vm,
};
use crate::schema::{BrowserSession, Route};

/// Replaces the first matching `(method, path)` entry, or appends if absent.
pub fn replace_route(routes: &mut Vec<Route>, next: Route) {
    if let Some(slot) = routes
        .iter_mut()
        .find(|entry| entry.method == next.method && entry.path == next.path)
    {
        *slot = next;
    } else {
        routes.push(next);
    }
}

/// Populated routes with `sandbox-worker` stopped so stopped-VM modals and confirms are enabled.
pub fn vm_stopped_routes(session: &BrowserSession) -> Result<Vec<Route>, serde_json::Error> {
    let mut routes = populated_routes(session)?;
    let stopped = stopped_persistent_vm();
    let vms = vec![stopped.clone(), stopped_job_vm()];
    replace_route(
        &mut routes,
        Route::get_ok("/v1/vms/page", &vm_page_from(vms.clone()))?,
    );
    replace_route(&mut routes, Route::get_ok("/v1/vms", &vms)?);
    replace_route(
        &mut routes,
        Route::get_ok(format!("/v1/vms/{DEMO_VM_ID}"), &stopped)?,
    );
    Ok(routes)
}

/// Populated routes with Web Shell enabled and configured/added/exited named sessions.
pub fn web_shell_routes(session: &BrowserSession) -> Result<Vec<Route>, serde_json::Error> {
    let mut routes = populated_routes(session)?;
    let vm = web_shell_vm();
    let vms = vec![vm.clone(), stopped_job_vm()];
    replace_route(
        &mut routes,
        Route::get_ok("/v1/vms/page", &vm_page_from(vms.clone()))?,
    );
    replace_route(&mut routes, Route::get_ok("/v1/vms", &vms)?);
    replace_route(
        &mut routes,
        Route::get_ok(format!("/v1/vms/{DEMO_VM_ID}"), &vm)?,
    );
    routes.push(Route::get_ok(
        format!("/v1/vms/{DEMO_VM_ID}/shell/sessions"),
        &demo_shell_sessions(),
    )?);
    routes.push(Route::get_ok(
        format!("/v1/vms/{DEMO_VM_ID}/shell/added-sessions"),
        &demo_shell_added_sessions(),
    )?);
    // Returning 200 without a WebSocket URL lets shell.js settle without a console error.
    routes.push(Route::post_ok(
        format!("/v1/vms/{DEMO_VM_ID}/shell/sessions"),
        &json!({ "status": "preview" }),
    )?);
    Ok(routes)
}

/// Populated routes with read-only config and deterministic mutation error/conflict responses.
pub fn edge_states_routes(session: &BrowserSession) -> Result<Vec<Route>, serde_json::Error> {
    let mut routes = populated_routes(session)?;
    replace_route(
        &mut routes,
        Route::get_ok("/v1/config", &readonly_config())?,
    );
    routes.push(Route::error(
        "PUT",
        format!("/v1/assets/{DEMO_ASSET_ID}/text"),
        409,
        "Asset was modified by another session",
    )?);
    routes.push(Route::error(
        "POST",
        "/v1/vms",
        400,
        "VM name 'sandbox-worker' already exists",
    )?);
    routes.push(Route::error(
        "POST",
        "/v1/host/updates/check",
        503,
        "Release index is temporarily unreachable",
    )?);
    // Place the body-matched conflict before the generic POST /v1/apitokens fallback.
    let conflict = Route::error(
        "POST",
        "/v1/apitokens",
        409,
        "API token 'duplicate-token' already exists",
    )?
    .with_body_contains("\"name\":\"duplicate-token\"");
    routes.insert(0, conflict);
    Ok(routes)
}
