use crate::App;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/identities", get(super::catalog::list))
        .route("/v1/identities/page", get(super::pages::identities))
        .route("/v1/identities/import", post(super::catalog::import))
        .route("/v1/identities/validate", post(super::catalog::validate))
        .route(
            "/v1/identities/{id}",
            get(super::catalog::get)
                .patch(super::catalog::update)
                .delete(super::catalog::delete),
        )
        .route("/v1/identities/{id}/rotate", post(super::actions::rotate))
        .route(
            "/v1/identities/{id}/certificate",
            post(super::actions::certificate),
        )
        .route("/v1/identities/{id}/lock", post(super::actions::lock))
        .route("/v1/identities/{id}/unlock", post(super::actions::unlock))
        .route("/v1/identities/{id}/check", post(super::actions::check))
        .route("/v1/identities/{id}/usage", get(super::catalog::usage))
        .route(
            "/v1/server-trust",
            get(super::trust::list).post(super::trust::create),
        )
        .route("/v1/server-trust/page", get(super::pages::trust))
        .route(
            "/v1/server-trust/{id}",
            get(super::trust::get)
                .put(super::trust::update)
                .delete(super::trust::delete),
        )
        .route(
            "/v1/vms/{id}/identities",
            get(super::bindings::get).put(super::bindings::update),
        )
        .route("/v1/identity-events/page", get(super::pages::events))
        .route("/v1/secrets/page", get(super::pages::secrets))
        .route("/v1/egress/proxies/page", get(super::pages::proxies))
        .route(
            "/v1/assets/{id}/credential-usage",
            get(super::catalog::asset_usage),
        )
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
}
