use crate::{App, identity, login, management, oidc, resources, tokens, users};
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

pub fn router(app: App) -> Router {
    Router::new()
        .merge(crate::egress_catalog::routes())
        .merge(crate::mounts::routes())
        .merge(crate::services::routes())
        .merge(crate::hardware::routes())
        .merge(crate::managed_identities::routes())
        .route(
            "/health",
            get(|| async { axum::Json(serde_json::json!({"status":"ok"})) }),
        )
        .route("/v1/auth/login", post(login::login))
        .route("/v1/auth/refresh", post(tokens::refresh))
        .route("/v1/auth/logout", post(tokens::logout))
        .route(
            "/v1/auth/oidc",
            get(oidc::configuration).post(oidc::exchange),
        )
        .route(
            "/v1/assets",
            get(crate::file_assets::list)
                .post(crate::file_assets::upload)
                .layer(DefaultBodyLimit::max(
                    app.runtime.config.asset_max_bytes() as usize
                )),
        )
        .route(
            "/v1/assets/{id}/source",
            get(crate::file_assets::source).put(crate::file_assets::update_source),
        )
        .route("/v1/assets/git", post(crate::file_assets::git))
        .route("/v1/assets/{id}/refresh", post(crate::file_assets::refresh))
        .route("/v1/assets/limits", get(crate::file_assets::limits))
        .route(
            "/v1/assets/import",
            axum::routing::post(crate::file_assets::import),
        )
        .route(
            "/v1/assets/{id}",
            axum::routing::put(crate::file_assets::alias).delete(crate::file_assets::delete),
        )
        .route(
            "/v1/assets/{id}/import",
            axum::routing::put(crate::file_assets::import_over),
        )
        .route(
            "/v1/assets/{id}/text",
            get(crate::asset_text::read).put(crate::asset_text::write),
        )
        .route(
            "/v1/assets/{id}/content",
            get(crate::file_assets::content)
                .put(crate::file_assets::replace)
                .layer(DefaultBodyLimit::max(
                    app.runtime.config.asset_max_bytes() as usize
                )),
        )
        .route("/v1/vms/page", get(crate::catalog_pages::vms))
        .route("/v1/assets/page", get(crate::catalog_pages::assets))
        .route("/v1/kernels/page", get(crate::catalog_pages::kernels))
        .route("/v1/kernels/{name}/source", get(crate::kernels::source))
        .route("/v1/kernels", get(crate::kernels::list))
        .route("/v1/kernels/import", post(crate::kernels::import))
        .route(
            "/v1/kernels/{name}",
            axum::routing::put(crate::kernels::alias).delete(crate::kernels::delete),
        )
        .route(
            "/v1/kernels/{name}/content",
            axum::routing::put(crate::kernels::upload).layer(DefaultBodyLimit::max(
                firemage_wire::KERNEL_MAX_BYTES as usize,
            )),
        )
        .route(
            "/v1/snapshots",
            get(crate::snapshots::list)
                .post(crate::snapshots::upload)
                .layer(DefaultBodyLimit::disable()),
        )
        .route("/v1/snapshots/limits", get(crate::snapshots::limits))
        .route(
            "/v1/snapshots/{id}",
            axum::routing::delete(crate::snapshots::delete),
        )
        .route(
            "/v1/snapshots/{id}/download",
            get(crate::snapshots::download),
        )
        .route("/v1/snapshots/{id}/trust", post(crate::snapshots::trust))
        .route("/v1/vms/{id}/snapshots", post(crate::snapshots::save))
        .route(
            "/v1/vms/{id}/snapshots/restore",
            post(crate::snapshots::restore),
        )
        .route("/v1/secrets", get(crate::secrets::list))
        .route(
            "/v1/secrets/{name}/source",
            axum::routing::put(crate::secrets::source),
        )
        .route("/v1/secrets/{name}/check", post(crate::secrets::check))
        .route("/v1/secrets/{name}/refresh", post(crate::secrets::refresh))
        .route(
            "/v1/secrets/{name}",
            axum::routing::put(crate::secrets::put).delete(crate::secrets::delete),
        )
        .route("/v1/me", get(identity::me))
        .route("/v1/host", get(management::host))
        .route("/v1/host/updates/check", post(crate::updater::check))
        .route("/v1/host/updates/status", get(crate::updater::status))
        .route("/v1/host/updates/install", post(crate::updater::install))
        .route("/v1/host/image-cache", get(crate::image_cache::usage))
        .route(
            "/v1/host/image-cache/prune",
            post(crate::image_cache::prune),
        )
        .route("/v1/activity/page", get(crate::catalog_pages::activity))
        .route("/v1/activity", get(management::activity))
        .route(
            "/v1/config",
            get(management::configuration).put(management::save),
        )
        .route("/v1/config/validate", post(management::validate))
        .route(
            "/v1/users/{id}",
            axum::routing::put(users::update).delete(users::delete),
        )
        .route("/v1/apitokens", get(tokens::list).post(tokens::create))
        .route("/v1/apitokens/{id}", axum::routing::delete(tokens::delete))
        .route("/v1/users", get(users::list).post(users::create))
        .route(
            "/v1/vms",
            get(resources::list_vms).post(resources::create_vm),
        )
        .route("/v1/vm-config/preview", post(crate::vm_config::preview))
        .route("/v1/vm-config/import", post(crate::vm_config::import))
        .route("/v1/manifests/apply", post(crate::manifest::apply))
        .route(
            "/v1/vms/{id}/config",
            get(crate::vm_config::export).put(crate::vm_config::import_existing),
        )
        .route(
            "/v1/vms/{id}/config/preview",
            post(crate::vm_config::preview_existing),
        )
        .route(
            "/v1/vms/{id}",
            get(resources::get_vm)
                .put(resources::update_vm)
                .delete(resources::delete_vm),
        )
        .route("/v1/vms/{id}/attachments", get(crate::attachments::list))
        .route("/v1/vms/{id}/update-status", get(crate::vm_updates::status))
        .route(
            "/v1/vms/{id}/monitoring",
            axum::routing::patch(crate::vm_updates::monitoring),
        )
        .route("/v1/vms/{id}/duplicate", post(crate::duplicate::duplicate))
        .route("/v1/vms/{id}/actions", post(resources::action))
        .route("/v1/vms/{id}/volumes", get(crate::volumes::list))
        .route(
            "/v1/vms/{id}/volumes/{name}",
            axum::routing::delete(crate::volumes::delete),
        )
        .route("/v1/vms/{id}/firecracker", post(resources::raw))
        .route("/v1/vms/{id}/files", get(resources::output))
        .route("/v1/vms/{id}/directory", get(crate::guest_files::directory))
        .route(
            "/v1/vms/{id}/files/download",
            get(crate::guest_files::download),
        )
        .route("/v1/vms/{id}/logs", get(crate::logs::read))
        .route("/v1/vms/{id}/runs", get(crate::runs::list))
        .route("/v1/vms/{id}/runs/delete", post(crate::runs::delete_many))
        .route(
            "/v1/vms/{id}/runs/{run}",
            get(crate::runs::get).delete(crate::runs::delete),
        )
        .route("/v1/vms/{id}/network", get(crate::network_monitor::list))
        .route(
            "/v1/vms/{id}/network/summary",
            get(crate::network_monitor::summary),
        )
        .route(
            "/v1/vms/{id}/network/clear",
            post(crate::network_monitor::clear),
        )
        .route(
            "/v1/vms/{id}/network/export",
            get(crate::network_monitor::export),
        )
        .route(
            "/v1/vms/{id}/network/pcap",
            get(crate::network_monitor::pcap),
        )
        .route(
            "/v1/network-events/clear",
            post(crate::network_monitor::clear_all),
        )
        .route(
            "/v1/networks/{name}/traffic",
            get(crate::network_monitor::traffic),
        )
        .route("/v1/vms/{id}/launch-plan", get(crate::launch_plan::read))
        .route(
            "/v1/vms/{id}/terminal",
            get(crate::terminal::status)
                .post(crate::terminal::input)
                .layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/v1/vms/{id}/shell/sessions",
            get(crate::web_shell::list).post(crate::web_shell::create),
        )
        .route(
            "/v1/vms/{id}/shell/sessions/{name}",
            axum::routing::delete(crate::web_shell::kill),
        )
        .route("/v1/vms/{id}/shell/ws", get(crate::web_shell::connect))
        .route("/v1/vms/{id}/egress", get(crate::egress::status))
        .route("/v1/egress/ca", get(crate::egress::ca))
        .route("/v1/egress/unix-grants", get(crate::egress::unix_grants))
        .route(
            "/v1/networks",
            get(resources::list_networks).post(resources::create_network),
        )
        .route(
            "/v1/networks/{name}/suggestion",
            get(crate::addressing::suggestion),
        )
        .route(
            "/v1/networks/{name}",
            get(resources::get_network)
                .delete(resources::delete_network)
                .put(resources::update_network),
        )
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024))
        .layer(axum::middleware::map_response(crate::error::json_errors))
        .merge(crate::browser::routes())
        .fallback(crate::assets::serve)
        .layer(axum::middleware::map_response(
            crate::browser::security_headers,
        ))
        .layer(axum::middleware::from_fn(crate::request_log::log_requests))
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            crate::update_install::admission::admit,
        ))
        .with_state(app)
}
