use crate::App;
use axum::{
    Router,
    routing::{get, put},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/v1/service-maps",
            get(super::catalog::list).post(super::catalog::create),
        )
        .route(
            "/v1/service-maps/{id}",
            get(super::catalog::get)
                .put(super::catalog::update)
                .delete(super::catalog::delete),
        )
        .route("/v1/service-maps/{id}/status", get(super::catalog::status))
        .route(
            "/v1/service-maps/{id}/events",
            get(super::events::list).delete(super::events::clear),
        )
        .route(
            "/v1/service-maps/{id}/events/export",
            get(super::events::export),
        )
        .route("/v1/vms/{id}/services", put(super::catalog::assign))
        .route(
            "/v1/vms/{id}/services/events/export",
            get(super::events::vm_export),
        )
        .route("/v1/vms/{id}/services/events", get(super::events::vm_list))
}
