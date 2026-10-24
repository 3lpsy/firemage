use crate::App;
use axum::{
    Router,
    routing::{get, put},
};
pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/mounts/{id}/status", get(super::status::status))
        .route("/v1/mounts/{id}/source", get(super::remote::connect))
        .route(
            "/v1/mounts",
            get(super::catalog::list).post(super::catalog::create),
        )
        .route(
            "/v1/mounts/{id}",
            get(super::catalog::get)
                .put(super::catalog::update)
                .delete(super::catalog::delete),
        )
        .route("/v1/mounts/{id}/grants", put(super::catalog::grant))
        .route(
            "/v1/mounts/{id}/grants/{user}",
            axum::routing::delete(super::catalog::revoke),
        )
        .route("/v1/vms/{id}/mounts", put(super::catalog::assign))
        .route("/v1/vms/{id}/mounts/status", get(super::progress::status))
        .route(
            "/v1/vms/{id}/mounts/diagnostics",
            get(super::progress::all_diagnostics),
        )
        .route(
            "/v1/vms/{id}/mounts/{mount}/diagnostics",
            get(super::progress::diagnostics),
        )
        .route(
            "/v1/vms/{id}/mounts/{mount}/retry",
            axum::routing::post(super::progress::retry),
        )
        .route(
            "/v1/credential-providers",
            get(super::providers::list).post(super::providers::create),
        )
        .route(
            "/v1/credential-providers/{id}",
            get(super::providers::get)
                .put(super::providers::update)
                .delete(super::providers::delete),
        )
}
