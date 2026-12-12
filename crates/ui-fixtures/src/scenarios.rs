//! Named preview scenarios for `firemage-ui-fixtures`.

use std::collections::BTreeMap;

pub use crate::data::CLOCK_EPOCH_MS;
use crate::data::{
    available_host_updates, expired_signed_out_session, member_session, signed_in_session,
    signed_out_session,
};
use crate::routes::{
    edge_states_routes, empty_routes, populated_routes, populated_sse, protected_paths,
    replace_route, vm_stopped_routes, web_shell_routes,
};
use crate::schema::{FixtureBundle, Route, SCHEMA_VERSION, Scenario, SseEvent};

const NAMES: &[&str] = &[
    "default",
    "empty",
    "signed-out",
    "login-expired",
    "error",
    "session-error",
    "session-expired",
    "member",
    "update-available",
    "vm-stopped",
    "web-shell",
    "edge-states",
];

/// Returns all available scenario names in stable order.
pub fn scenario_names() -> &'static [&'static str] {
    NAMES
}

/// Builds a single named scenario, or `Ok(None)` when `name` is unknown.
pub fn scenario(name: &str) -> Result<Option<Scenario>, serde_json::Error> {
    let result = match name {
        "default" => build(
            "Signed-in administrator with running and stopped VMs, catalogs, and host metrics",
            populated_routes(&signed_in_session())?,
            populated_sse(),
        ),
        "empty" => build(
            "Signed-in administrator with empty inventories",
            empty_routes(&signed_in_session())?,
            Vec::new(),
        ),
        "signed-out" => signed_out()?,
        "login-expired" => login_expired()?,
        "error" => error()?,
        "session-error" => session_error()?,
        "session-expired" => session_expired()?,
        "member" => build(
            "Signed-in non-administrator member with read-only catalog navigation",
            populated_routes(&member_session())?,
            populated_sse(),
        ),
        "update-available" => update_available()?,
        "vm-stopped" => build(
            "Signed-in administrator with sandbox-worker stopped for disk, env, boot and snapshot modals",
            vm_stopped_routes(&signed_in_session())?,
            populated_sse(),
        ),
        "web-shell" => build(
            "Signed-in administrator with Web Shell enabled and named sessions",
            web_shell_routes(&signed_in_session())?,
            populated_sse(),
        ),
        "edge-states" => build(
            "Signed-in administrator with read-only config and deterministic mutation errors",
            edge_states_routes(&signed_in_session())?,
            populated_sse(),
        ),
        _ => return Ok(None),
    };
    Ok(Some(result))
}

/// Builds the full schema v1 fixture bundle containing every scenario.
pub fn bundle() -> Result<FixtureBundle, serde_json::Error> {
    let mut scenarios = BTreeMap::new();
    for name in NAMES {
        if let Some(entry) = scenario(name)? {
            scenarios.insert((*name).to_owned(), entry);
        }
    }
    Ok(FixtureBundle {
        schema_version: SCHEMA_VERSION,
        base_path: "/".to_owned(),
        scenarios,
    })
}

fn build(description: &str, routes: Vec<Route>, sse: Vec<SseEvent>) -> Scenario {
    Scenario {
        description: description.to_owned(),
        cookies: BTreeMap::new(),
        local_storage: BTreeMap::new(),
        clock_epoch_ms: CLOCK_EPOCH_MS,
        routes,
        sse,
    }
}

fn update_available() -> Result<Scenario, serde_json::Error> {
    let mut routes = populated_routes(&signed_in_session())?;
    let available = available_host_updates();
    replace_route(
        &mut routes,
        Route::get_ok("/v1/host/updates/status", &available)?,
    );
    routes.push(Route::post_ok("/v1/host/updates/check", &available)?);
    Ok(build(
        "Signed-in administrator with a newer Firemage host release available",
        routes,
        populated_sse(),
    ))
}

fn signed_out() -> Result<Scenario, serde_json::Error> {
    let mut routes = vec![
        Route::get_ok("/v1/browser/session", &signed_out_session())?,
        Route::error(
            "POST",
            "/v1/browser/login",
            401,
            "Invalid username or password",
        )?,
    ];
    for path in protected_paths() {
        routes.push(Route::get_error(path, 401, "Authentication required")?);
    }
    Ok(build(
        "Unauthenticated browser session showing the sign-in screen",
        routes,
        Vec::new(),
    ))
}

fn login_expired() -> Result<Scenario, serde_json::Error> {
    let mut routes = vec![Route::get_ok(
        "/v1/browser/session",
        &expired_signed_out_session(),
    )?];
    for path in protected_paths() {
        routes.push(Route::get_error(path, 401, "Authentication required")?);
    }
    Ok(build(
        "Unauthenticated browser session with an expired-session notice on the sign-in screen",
        routes,
        Vec::new(),
    ))
}

fn session_error() -> Result<Scenario, serde_json::Error> {
    let mut routes = vec![Route::get_error(
        "/v1/browser/session",
        503,
        "Firemage backend is temporarily unavailable",
    )?];
    for path in protected_paths() {
        routes.push(Route::get_error(
            path,
            503,
            "Firemage backend is temporarily unavailable",
        )?);
    }
    Ok(build(
        "Browser session endpoint returns 503 showing the unable-to-connect screen",
        routes,
        Vec::new(),
    ))
}

fn session_expired() -> Result<Scenario, serde_json::Error> {
    let mut routes = vec![Route::get_ok("/v1/browser/session", &signed_in_session())?];
    for path in protected_paths() {
        routes.push(Route::get_error(path, 401, "Session expired")?);
    }
    Ok(build(
        "Signed-in shell receives 401 and raises the session-expired sign-in dialog",
        routes,
        Vec::new(),
    ))
}

fn error() -> Result<Scenario, serde_json::Error> {
    let mut routes = vec![Route::get_ok("/v1/browser/session", &signed_in_session())?];
    for path in protected_paths() {
        routes.push(Route::get_error(
            path,
            503,
            "Firemage backend is temporarily unavailable",
        )?);
    }
    Ok(build(
        "Browser session loads while data endpoints return 503 unavailable",
        routes,
        Vec::new(),
    ))
}
