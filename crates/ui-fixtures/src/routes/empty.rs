use firemage_wire::{
    ActivityEntry, FileAsset, HardwareEventPage, IdentityEvent, ImageCacheUsage, Kernel,
    ManagedIdentity, NetworkEventList, NetworkSummary, Page, SecretMetadata, ServerTrust,
    ServiceEventPage, Vm, VmInventorySummary, VmPage,
};

use super::populated::page_of;
use crate::data::{
    DEMO_SERVICE_ID, DEMO_VM_ID, demo_asset_limits, demo_config, demo_host_updates,
    demo_service_maps, demo_snapshot_limits, empty_hardware_inventory, empty_host,
};
use crate::schema::{BrowserSession, Route};

pub fn empty_routes(session: &BrowserSession) -> Result<Vec<Route>, serde_json::Error> {
    let empty_vms = VmPage {
        records: Page {
            items: Vec::new(),
            total: 0,
            resource_total: 0,
            page: 1,
            per_page: 25,
        },
        summary: VmInventorySummary::default(),
    };
    let empty_cache = ImageCacheUsage {
        max_bytes: 16 * 1024 * 1024 * 1024,
        used_bytes: 0,
        blobs: 0,
        sources: Vec::new(),
    };
    let mut routes = vec![
        Route::get_ok("/v1/browser/session", session)?,
        Route::get_ok("/v1/vms/page", &empty_vms)?,
        Route::get_ok("/v1/vms", &Vec::<Vm>::new())?,
        Route::get_ok("/v1/networks", &Vec::<serde_json::Value>::new())?,
        Route::get_ok("/v1/kernels/page", &page_of(Vec::<Kernel>::new()))?,
        Route::get_ok("/v1/kernels", &Vec::<Kernel>::new())?,
        Route::get_ok("/v1/assets/page", &page_of(Vec::<FileAsset>::new()))?,
        Route::get_ok("/v1/assets", &Vec::<FileAsset>::new())?,
        Route::get_ok("/v1/assets/limits", &demo_asset_limits())?,
        Route::get_ok("/v1/snapshots", &Vec::<serde_json::Value>::new())?,
        Route::get_ok("/v1/snapshots/limits", &demo_snapshot_limits())?,
        Route::get_ok("/v1/secrets", &Vec::<SecretMetadata>::new())?,
        Route::get_ok("/v1/secrets/page", &page_of(Vec::<SecretMetadata>::new()))?,
        Route::get_ok("/v1/credential-providers", &Vec::<serde_json::Value>::new())?,
        Route::get_ok(
            "/v1/identities/page",
            &page_of(Vec::<ManagedIdentity>::new()),
        )?,
        Route::get_ok("/v1/server-trust/page", &page_of(Vec::<ServerTrust>::new()))?,
        Route::get_ok(
            "/v1/identity-events/page",
            &page_of(Vec::<IdentityEvent>::new()),
        )?,
        Route::get_ok("/v1/mounts", &Vec::<serde_json::Value>::new())?,
        Route::get_ok("/v1/service-maps", &Vec::<serde_json::Value>::new())?,
        Route::get_ok(
            format!("/v1/service-maps/{DEMO_SERVICE_ID}/events"),
            &ServiceEventPage::default(),
        )?,
        Route::get_ok("/v1/egress/policies", &Vec::<serde_json::Value>::new())?,
        Route::get_ok("/v1/egress/proxies", &Vec::<serde_json::Value>::new())?,
        Route::get_ok("/v1/egress/unix-grants", &Vec::<serde_json::Value>::new())?,
        Route::get_ok("/v1/hardware", &empty_hardware_inventory())?,
        Route::get_ok(
            "/v1/hardware/events",
            &HardwareEventPage {
                events: Vec::new(),
                next_cursor: None,
            },
        )?,
        Route::get_ok("/v1/host", &empty_host())?,
        Route::get_ok("/v1/host/updates/status", &demo_host_updates())?,
        Route::get_ok("/v1/host/image-cache", &empty_cache)?,
        Route::get_ok("/v1/config", &demo_config())?,
        Route::get_ok("/v1/activity/page", &page_of(Vec::<ActivityEntry>::new()))?,
        Route::get_ok("/v1/activity", &Vec::<ActivityEntry>::new())?,
        Route::get_ok("/v1/apitokens", &Vec::<serde_json::Value>::new())?,
        Route::get_ok("/v1/users", &Vec::<serde_json::Value>::new())?,
        Route::get_ok(
            format!("/v1/vms/{DEMO_VM_ID}/network"),
            &NetworkEventList::default(),
        )?,
        Route::get_ok(
            format!("/v1/vms/{DEMO_VM_ID}/network/summary"),
            &NetworkSummary::default(),
        )?,
        Route::get_ok(
            format!("/v1/vms/{DEMO_VM_ID}/services/events"),
            &ServiceEventPage::default(),
        )?,
        Route::get_error(format!("/v1/vms/{DEMO_VM_ID}"), 404, "VM not found")?,
    ];
    if let Some(service) = demo_service_maps().first() {
        routes.push(Route::get_ok(
            format!("/v1/service-maps/{DEMO_SERVICE_ID}"),
            service,
        )?);
    }
    Ok(routes)
}

pub fn protected_paths() -> Vec<String> {
    vec![
        "/v1/vms/page".to_owned(),
        "/v1/vms".to_owned(),
        format!("/v1/vms/{DEMO_VM_ID}"),
        "/v1/networks".to_owned(),
        "/v1/kernels/page".to_owned(),
        "/v1/kernels".to_owned(),
        "/v1/assets/page".to_owned(),
        "/v1/assets".to_owned(),
        "/v1/snapshots".to_owned(),
        "/v1/secrets".to_owned(),
        "/v1/credential-providers".to_owned(),
        "/v1/identities/page".to_owned(),
        "/v1/server-trust/page".to_owned(),
        "/v1/identity-events/page".to_owned(),
        "/v1/mounts".to_owned(),
        "/v1/service-maps".to_owned(),
        "/v1/egress/policies".to_owned(),
        "/v1/egress/proxies".to_owned(),
        "/v1/hardware".to_owned(),
        "/v1/hardware/events".to_owned(),
        "/v1/host".to_owned(),
        "/v1/host/updates/status".to_owned(),
        "/v1/config".to_owned(),
        "/v1/activity/page".to_owned(),
        "/v1/apitokens".to_owned(),
        "/v1/users".to_owned(),
    ]
}
