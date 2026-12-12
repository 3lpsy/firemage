use crate::App;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/hardware", get(firemage_server_hardware::catalog::list))
        .route(
            "/v1/hardware/devices",
            post(firemage_server_hardware::catalog::enroll),
        )
        .route(
            "/v1/hardware/devices/{id}",
            get(firemage_server_hardware::catalog::get)
                .put(firemage_server_hardware::catalog::rename)
                .delete(firemage_server_hardware::catalog::delete),
        )
        .route(
            "/v1/hardware/discovery",
            post(firemage_server_hardware::discovery::start),
        )
        .route(
            "/v1/hardware/discovery/{id}",
            get(firemage_server_hardware::discovery::get)
                .delete(firemage_server_hardware::discovery::stop),
        )
        .route(
            "/v1/hardware/events",
            get(firemage_server_hardware::vm::events),
        )
        .route(
            "/v1/vms/{id}/hardware",
            get(firemage_server_hardware::vm::get).put(firemage_server_hardware::vm::update),
        )
        .route(
            "/v1/vms/{id}/hardware/events",
            get(firemage_server_hardware::vm::vm_events),
        )
        .layer(DefaultBodyLimit::max(16 * 1024))
}
