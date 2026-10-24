use crate::App;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/hardware", get(super::catalog::list))
        .route("/v1/hardware/devices", post(super::catalog::enroll))
        .route(
            "/v1/hardware/devices/{id}",
            get(super::catalog::get)
                .put(super::catalog::rename)
                .delete(super::catalog::delete),
        )
        .route("/v1/hardware/discovery", post(super::discovery::start))
        .route(
            "/v1/hardware/discovery/{id}",
            get(super::discovery::get).delete(super::discovery::stop),
        )
        .route("/v1/hardware/events", get(super::vm::events))
        .route(
            "/v1/vms/{id}/hardware",
            get(super::vm::get).put(super::vm::update),
        )
        .route("/v1/vms/{id}/hardware/events", get(super::vm::vm_events))
        .layer(DefaultBodyLimit::max(16 * 1024))
}
