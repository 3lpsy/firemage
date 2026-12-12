use firemage_wire::Page;
use serde_json::json;

use super::vm::push_vm_routes;
use crate::data::{
    DEMO_ASSET_ID, DEMO_ASSET_REMOTE_ID, DEMO_IDENTITY_ID, DEMO_IDENTITY_MANUAL_ID, DEMO_MOUNT_ID,
    DEMO_NETWORK_ID, DEMO_POLICY_ID, DEMO_POLICY_SECONDARY_ID, DEMO_PROXY_ID,
    DEMO_PROXY_SECONDARY_ID, DEMO_SERVICE_ID, DEMO_TRUST_ID, DEMO_TRUST_UNUSED_ID, demo_activity,
    demo_asset_limits, demo_asset_source, demo_asset_text, demo_assets, demo_config,
    demo_config_validation, demo_created_token, demo_credential_providers, demo_egress_policies,
    demo_egress_proxies, demo_hardware_events, demo_hardware_inventory, demo_host,
    demo_host_updates, demo_identities, demo_identity_events, demo_identity_usage,
    demo_image_cache, demo_kernels, demo_mounts, demo_network_traffic, demo_networks, demo_secrets,
    demo_server_trusts, demo_service_events, demo_service_maps, demo_snapshot_limits,
    demo_snapshots, demo_tokens, demo_unix_grants, demo_users, demo_vm_page, demo_vms,
};
use crate::schema::{BrowserSession, Route};

pub fn page_of<T>(items: Vec<T>) -> Page<T> {
    let total = items.len() as u64;
    Page {
        items,
        total,
        resource_total: total,
        page: 1,
        per_page: 25,
    }
}

pub fn populated_routes(session: &BrowserSession) -> Result<Vec<Route>, serde_json::Error> {
    let vms = demo_vms();
    let policies = demo_egress_policies();
    let proxies = demo_egress_proxies();
    let mounts = demo_mounts();
    let services = demo_service_maps();
    let identities = demo_identities();
    let trusts = demo_server_trusts();
    let mut routes = vec![
        Route::get_ok("/v1/browser/session", session)?,
        Route::get_ok("/v1/vms/page", &demo_vm_page())?,
        Route::get_ok("/v1/vms", &vms)?,
        Route::get_ok("/v1/networks", &demo_networks())?,
        Route::get_ok(
            format!("/v1/networks/{DEMO_NETWORK_ID}/traffic"),
            &demo_network_traffic(),
        )?,
        Route::get_ok(
            format!("/v1/networks/{DEMO_NETWORK_ID}/suggestion"),
            &json!({ "address": "10.66.0.12" }),
        )?,
        Route::get_ok("/v1/kernels/page", &page_of(demo_kernels()))?,
        Route::get_ok("/v1/kernels", &demo_kernels())?,
        Route::get_ok("/v1/assets/page", &page_of(demo_assets()))?,
        Route::get_ok("/v1/assets", &demo_assets())?,
        Route::get_ok("/v1/assets/limits", &demo_asset_limits())?,
        Route::get_ok(
            format!("/v1/assets/{DEMO_ASSET_ID}/text"),
            &demo_asset_text(),
        )?,
        Route::get_ok(
            format!("/v1/assets/{DEMO_ASSET_ID}/credential-usage"),
            &Vec::<String>::new(),
        )?,
        Route::get_ok(
            format!("/v1/assets/{DEMO_ASSET_REMOTE_ID}/source"),
            &demo_asset_source(),
        )?,
        Route::get_ok(
            format!("/v1/assets/{DEMO_ASSET_REMOTE_ID}/credential-usage"),
            &Vec::<String>::new(),
        )?,
        Route::get_ok("/v1/snapshots", &demo_snapshots())?,
        Route::get_ok("/v1/snapshots/limits", &demo_snapshot_limits())?,
        Route::get_ok("/v1/secrets", &demo_secrets())?,
        Route::get_ok("/v1/secrets/page", &page_of(demo_secrets()))?,
        Route::get_ok("/v1/credential-providers", &demo_credential_providers())?,
        Route::get_ok("/v1/identities/page", &page_of(identities.clone()))?,
        Route::get_ok(
            format!("/v1/identities/{DEMO_IDENTITY_ID}/usage"),
            &demo_identity_usage(),
        )?,
        Route::get_ok(
            format!("/v1/identities/{DEMO_IDENTITY_MANUAL_ID}/usage"),
            &Vec::<serde_json::Value>::new(),
        )?,
        Route::get_ok("/v1/server-trust/page", &page_of(trusts.clone()))?,
        Route::get_ok("/v1/identity-events/page", &page_of(demo_identity_events()))?,
        Route::get_ok("/v1/mounts", &mounts)?,
        Route::get_ok("/v1/service-maps", &services)?,
        Route::get_ok(
            format!("/v1/service-maps/{DEMO_SERVICE_ID}/events"),
            &demo_service_events(),
        )?,
        Route::get_ok("/v1/egress/policies", &policies)?,
        Route::get_ok("/v1/egress/proxies", &proxies)?,
        Route::get_ok("/v1/egress/unix-grants", &demo_unix_grants())?,
        Route::get_ok("/v1/hardware", &demo_hardware_inventory())?,
        Route::get_ok("/v1/hardware/events", &demo_hardware_events())?,
        Route::get_ok("/v1/host", &demo_host())?,
        Route::get_ok("/v1/host/updates/status", &demo_host_updates())?,
        Route::get_ok("/v1/host/image-cache", &demo_image_cache())?,
        Route::get_ok("/v1/config", &demo_config())?,
        Route::post_ok("/v1/config/validate", &demo_config_validation())?,
        Route::get_ok("/v1/activity/page", &page_of(demo_activity()))?,
        Route::get_ok("/v1/activity", &demo_activity())?,
        Route::get_ok("/v1/apitokens", &demo_tokens())?,
        Route::post_ok("/v1/apitokens", &demo_created_token())?,
        Route::get_ok("/v1/users", &demo_users())?,
    ];
    if let Some(identity) = identities.first() {
        routes.push(Route::get_ok(
            format!("/v1/identities/{DEMO_IDENTITY_ID}"),
            identity,
        )?);
    }
    if let Some(identity) = identities.get(1) {
        routes.push(Route::get_ok(
            format!("/v1/identities/{DEMO_IDENTITY_MANUAL_ID}"),
            identity,
        )?);
    }
    if let Some(trust) = trusts.first() {
        routes.push(Route::get_ok(
            format!("/v1/server-trust/{DEMO_TRUST_ID}"),
            trust,
        )?);
    }
    if let Some(trust) = trusts.get(1) {
        routes.push(Route::get_ok(
            format!("/v1/server-trust/{DEMO_TRUST_UNUSED_ID}"),
            trust,
        )?);
    }
    if let Some(policy) = policies.first() {
        routes.push(Route::get_ok(
            format!("/v1/egress/policies/{DEMO_POLICY_ID}"),
            policy,
        )?);
    }
    if let Some(policy) = policies.get(1) {
        routes.push(Route::get_ok(
            format!("/v1/egress/policies/{DEMO_POLICY_SECONDARY_ID}"),
            policy,
        )?);
    }
    if let Some(proxy) = proxies.first() {
        routes.push(Route::get_ok(
            format!("/v1/egress/proxies/{DEMO_PROXY_ID}"),
            proxy,
        )?);
    }
    if let Some(proxy) = proxies.get(1) {
        routes.push(Route::get_ok(
            format!("/v1/egress/proxies/{DEMO_PROXY_SECONDARY_ID}"),
            proxy,
        )?);
    }
    if let Some(mount) = mounts.first() {
        routes.push(Route::get_ok(format!("/v1/mounts/{DEMO_MOUNT_ID}"), mount)?);
    }
    if let Some(service) = services.first() {
        routes.push(Route::get_ok(
            format!("/v1/service-maps/{DEMO_SERVICE_ID}"),
            service,
        )?);
    }
    if let Some(vm) = vms.first() {
        push_vm_routes(&mut routes, vm, false)?;
    }
    if let Some(job) = vms.get(1) {
        push_vm_routes(&mut routes, job, true)?;
    }
    Ok(routes)
}
