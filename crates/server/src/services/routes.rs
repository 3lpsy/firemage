use crate::App;
use axum::{
    Router,
    routing::{get, put},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/v1/service-maps",
            get(firemage_server_services::catalog::list)
                .post(firemage_server_services::catalog::create),
        )
        .route(
            "/v1/service-maps/{id}",
            get(firemage_server_services::catalog::get)
                .put(firemage_server_services::catalog::update)
                .delete(firemage_server_services::catalog::delete),
        )
        .route(
            "/v1/service-maps/{id}/status",
            get(firemage_server_services::catalog::status),
        )
        .route(
            "/v1/service-maps/{id}/events",
            get(firemage_server_services::events::list)
                .delete(firemage_server_services::events::clear),
        )
        .route(
            "/v1/service-maps/{id}/events/export",
            get(firemage_server_services::events::export),
        )
        .route(
            "/v1/vms/{id}/services",
            put(firemage_server_services::catalog::assign),
        )
        .route(
            "/v1/vms/{id}/services/events/export",
            get(firemage_server_services::events::vm_export),
        )
        .route(
            "/v1/vms/{id}/services/events",
            get(firemage_server_services::events::vm_list),
        )
}
