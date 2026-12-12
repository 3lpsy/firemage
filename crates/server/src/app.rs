use crate::{App, identity, login, management, oidc, resources, tokens, users};
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

pub fn router(app: App) -> Router {
    let tracing_enabled = app.tracing_enabled;
    let router = Router::new()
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
            get(firemage_server_file_assets::list).post(firemage_server_file_assets::upload),
        )
        .route(
            "/v1/assets/{id}/source",
            get(firemage_server_file_assets::source)
                .put(firemage_server_file_assets::update_source),
        )
        .route("/v1/assets/git", post(firemage_server_file_assets::git))
        .route(
            "/v1/assets/{id}/refresh",
            post(firemage_server_file_assets::refresh),
        )
        .route(
            "/v1/assets/limits",
            get(firemage_server_file_assets::limits),
        )
        .route(
            "/v1/assets/import",
            axum::routing::post(firemage_server_file_assets::import),
        )
        .route(
            "/v1/assets/{id}",
            axum::routing::put(firemage_server_file_assets::alias)
                .delete(firemage_server_file_assets::delete),
        )
        .route(
            "/v1/assets/{id}/import",
            axum::routing::put(firemage_server_file_assets::import_over),
        )
        .route(
            "/v1/assets/{id}/text",
            get(firemage_server_file_assets::read_text)
                .put(firemage_server_file_assets::write_text),
        )
        .route(
            "/v1/assets/{id}/content",
            get(firemage_server_file_assets::content).put(firemage_server_file_assets::replace),
        )
        .route("/v1/vms/page", get(crate::catalog_pages::vms))
        .route("/v1/assets/page", get(crate::catalog_pages::assets))
        .route("/v1/kernels/page", get(crate::catalog_pages::kernels))
        .route(
            "/v1/kernels/{name}/source",
            get(firemage_server_kernels::source),
        )
        .route("/v1/kernels", get(firemage_server_kernels::list))
        .route("/v1/kernels/import", post(firemage_server_kernels::import))
        .route(
            "/v1/kernels/{name}",
            axum::routing::put(firemage_server_kernels::alias)
                .delete(firemage_server_kernels::delete),
        )
        .route(
            "/v1/kernels/{name}/content",
            axum::routing::put(firemage_server_kernels::upload),
        )
        .route(
            "/v1/snapshots",
            get(firemage_server_snapshots::list)
                .post(firemage_server_snapshots::upload)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/v1/snapshots/limits",
            get(firemage_server_snapshots::limits),
        )
        .route(
            "/v1/snapshots/{id}",
            axum::routing::delete(firemage_server_snapshots::delete),
        )
        .route(
            "/v1/snapshots/{id}/download",
            get(firemage_server_snapshots::download),
        )
        .route(
            "/v1/snapshots/{id}/trust",
            post(firemage_server_snapshots::trust),
        )
        .route(
            "/v1/vms/{id}/snapshots",
            post(firemage_server_snapshots::save),
        )
        .route(
            "/v1/vms/{id}/snapshots/restore",
            post(firemage_server_snapshots::restore),
        )
        .route("/v1/secrets", get(firemage_server_secrets::list))
        .route(
            "/v1/secrets/{name}/source",
            axum::routing::put(firemage_server_secrets::source),
        )
        .route(
            "/v1/secrets/{name}/check",
            post(firemage_server_secrets::check),
        )
        .route(
            "/v1/secrets/{name}/refresh",
            post(firemage_server_secrets::refresh),
        )
        .route(
            "/v1/secrets/{name}",
            axum::routing::put(firemage_server_secrets::put)
                .delete(firemage_server_secrets::delete),
        )
        .route("/v1/me", get(identity::me))
        .route("/v1/host", get(management::host))
        .route("/v1/host/updates/check", post(crate::updater::check))
        .route("/v1/host/updates/status", get(crate::updater::status))
        .route("/v1/host/updates/install", post(crate::updater::install))
        .route(
            "/v1/host/image-cache",
            get(firemage_server_image_cache::usage),
        )
        .route(
            "/v1/host/image-cache/prune",
            post(firemage_server_image_cache::prune),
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
        .route("/v1/apitokens/rotate", post(tokens::rotate))
        .route("/v1/apitokens/{id}", axum::routing::delete(tokens::delete))
        .route("/v1/users", get(users::list).post(users::create))
        .route(
            "/v1/vms",
            get(resources::list_vms).post(resources::create_vm),
        )
        .route("/v1/vm-config/preview", post(crate::vm_config::preview))
        .route("/v1/vm-config/import", post(crate::vm_config::import))
        .route("/v1/manifests/apply", post(crate::manifest::apply))
        .route("/v1/manifests/preflight", post(crate::manifest::preflight))
        .route(
            "/v1/manifests/bundle/plan",
            post(crate::manifest_bundle::plan).layer(crate::manifest_bundle::body_limit()),
        )
        .route(
            "/v1/manifests/bundle/apply",
            post(crate::manifest_bundle::apply).layer(crate::manifest_bundle::body_limit()),
        )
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
        .route("/v1/vms/{id}/volumes", get(firemage_server_volumes::list))
        .route(
            "/v1/vms/{id}/volumes/{name}",
            axum::routing::delete(firemage_server_volumes::delete),
        )
        .route("/v1/vms/{id}/firecracker", post(resources::raw))
        .route("/v1/vms/{id}/files", get(resources::output))
        .route(
            "/v1/vms/{id}/directory",
            get(firemage_server_guest_files::directory),
        )
        .route(
            "/v1/vms/{id}/files/download",
            get(firemage_server_guest_files::download),
        )
        .route("/v1/vms/{id}/logs", get(firemage_server_logs::read))
        .route("/v1/vms/{id}/vm-logs", get(firemage_server_vm_logs::query))
        .route(
            "/v1/vms/{id}/vm-logs/summary",
            get(firemage_server_vm_logs::summary),
        )
        .route(
            "/v1/vms/{id}/vm-logs/export",
            get(firemage_server_vm_logs::export),
        )
        .route(
            "/v1/vms/{id}/vm-logs/stream",
            get(firemage_server_vm_logs::stream),
        )
        .route(
            "/v1/vms/{id}/vm-logs/clear",
            post(firemage_server_vm_logs::clear),
        )
        .route("/v1/vms/{id}/runs", get(firemage_server_runs::list))
        .route(
            "/v1/vms/{id}/runs/delete",
            post(firemage_server_runs::delete_many),
        )
        .route(
            "/v1/vms/{id}/runs/{run}",
            get(firemage_server_runs::get).delete(firemage_server_runs::delete),
        )
        .route(
            "/v1/vms/{id}/network",
            get(firemage_server_network_monitor::list),
        )
        .route(
            "/v1/vms/{id}/network/summary",
            get(firemage_server_network_monitor::summary),
        )
        .route(
            "/v1/vms/{id}/network/clear",
            post(firemage_server_network_monitor::clear),
        )
        .route(
            "/v1/vms/{id}/network/export",
            get(firemage_server_network_monitor::export),
        )
        .route(
            "/v1/vms/{id}/network/pcap",
            get(firemage_server_network_monitor::pcap),
        )
        .route(
            "/v1/network-events/clear",
            post(firemage_server_network_monitor::clear_all),
        )
        .route(
            "/v1/networks/{name}/traffic",
            get(firemage_server_network_monitor::traffic),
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
        .route(
            "/v1/vms/{id}/shell/added-sessions",
            get(crate::web_shell::added::list).post(crate::web_shell::added::add),
        )
        .route(
            "/v1/vms/{id}/shell/added-sessions/{name}",
            axum::routing::delete(crate::web_shell::added::delete),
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
        .layer(axum::middleware::map_response_with_state(
            crate::browser::content_security_policy(&app.runtime.config.rum()),
            crate::browser::security_headers,
        ))
        .layer(axum::middleware::from_fn(crate::request_log::log_requests))
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            crate::update_install::admission::admit,
        ))
        .with_state(app);
    router.layer(axum::middleware::from_fn_with_state(
        tracing_enabled,
        firemage_telemetry::trace_request,
    ))
}
