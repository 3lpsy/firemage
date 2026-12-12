use firemage_mount_types::{MountDiagnostics, VmMountStatus};
use firemage_wire::{
    CatalogEgressPolicy, CatalogMount, CatalogServiceMap, CatalogUpstreamProxy, CreatedApiToken,
    CredentialProvider, FileAssetText, GuestDirectory, HardwareEventPage, HardwareInventory,
    HostSummary, HostUpdateStatus, LaunchPlan, LogPage, ManagedIdentity, Network, NetworkEventKind,
    NetworkEventList, NetworkSummary, NetworkTraffic, Page, ResourceSourceView, RunList,
    ServerTrust, ServiceEventPage, ShellSession, ShellSessionDefinition, TerminalStatus, Vm,
    VmConfigExport, VmHardware, VmIdentityBindings, VmPage, VmState, VolumeView,
};

use crate::data::{
    DEMO_ASSET_ID, DEMO_ASSET_REMOTE_ID, DEMO_IDENTITY_ID, DEMO_JOB_ID, DEMO_NETWORK_ID,
    DEMO_SERVICE_ID, DEMO_TRUST_ID, DEMO_VM_ID,
};
use crate::{BrowserSession, SCHEMA_VERSION, bundle, scenario, scenario_names};

#[test]
fn bundle_exposes_schema_v1_and_all_scenarios() {
    let emitted = bundle().unwrap();
    assert_eq!(emitted.schema_version, SCHEMA_VERSION);
    assert_eq!(emitted.base_path, "/");
    let keys: Vec<&str> = emitted.scenarios.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        vec![
            "default",
            "edge-states",
            "empty",
            "error",
            "login-expired",
            "member",
            "session-error",
            "session-expired",
            "signed-out",
            "update-available",
            "vm-stopped",
            "web-shell",
        ]
    );
    for name in scenario_names() {
        assert!(emitted.scenarios.contains_key(*name), "missing {name}");
    }
    assert!(scenario("nonexistent").unwrap().is_none());
}

#[test]
fn default_scenario_roundtrips_through_real_wire_types() {
    let default = scenario("default").unwrap().unwrap();
    let route = |path: &str| {
        default
            .routes
            .iter()
            .find(|entry| entry.path == path)
            .unwrap_or_else(|| panic!("missing route {path}"))
    };
    let session: BrowserSession =
        serde_json::from_value(route("/v1/browser/session").body.clone()).unwrap();
    assert!(session.user.as_ref().is_some_and(|user| user.admin));

    let vm_page: VmPage = serde_json::from_value(route("/v1/vms/page").body.clone()).unwrap();
    assert_eq!(vm_page.records.items.len(), 2);
    assert_eq!(vm_page.summary.running, 1);

    let vm: Vm =
        serde_json::from_value(route(&format!("/v1/vms/{DEMO_VM_ID}")).body.clone()).unwrap();
    assert_eq!(vm.spec.name, "sandbox-worker");

    let runs: RunList =
        serde_json::from_value(route(&format!("/v1/vms/{DEMO_JOB_ID}/runs")).body.clone()).unwrap();
    assert_eq!(runs.runs.len(), 2);

    let networks: Vec<Network> =
        serde_json::from_value(route("/v1/networks").body.clone()).unwrap();
    assert_eq!(networks.len(), 1);
    let traffic: NetworkTraffic = serde_json::from_value(
        route(&format!("/v1/networks/{DEMO_NETWORK_ID}/traffic"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(traffic.vms.len(), 2);

    let host: HostSummary = serde_json::from_value(route("/v1/host").body.clone()).unwrap();
    assert!(host.kvm_available);
    assert_eq!(host.vms.total, 2);

    let policies: Vec<CatalogEgressPolicy> =
        serde_json::from_value(route("/v1/egress/policies").body.clone()).unwrap();
    assert_eq!(policies.len(), 2);
    let proxies: Vec<CatalogUpstreamProxy> =
        serde_json::from_value(route("/v1/egress/proxies").body.clone()).unwrap();
    assert_eq!(proxies.len(), 2);

    let mounts: Vec<CatalogMount> =
        serde_json::from_value(route("/v1/mounts").body.clone()).unwrap();
    assert_eq!(mounts.len(), 1);
    let mount_status: VmMountStatus = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/mounts/status"))
            .body
            .clone(),
    )
    .unwrap();
    assert!(mount_status.ensure_valid().is_ok());
    let mount_diags: Vec<MountDiagnostics> = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/mounts/diagnostics"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(mount_diags.len(), 1);

    let services: Vec<CatalogServiceMap> =
        serde_json::from_value(route("/v1/service-maps").body.clone()).unwrap();
    assert_eq!(services.len(), 1);
    let service_events: ServiceEventPage = serde_json::from_value(
        route(&format!("/v1/service-maps/{DEMO_SERVICE_ID}/events"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(service_events.events.len(), 1);

    let providers: Vec<CredentialProvider> =
        serde_json::from_value(route("/v1/credential-providers").body.clone()).unwrap();
    assert_eq!(providers.len(), 1);
    let identities: Page<ManagedIdentity> =
        serde_json::from_value(route("/v1/identities/page").body.clone()).unwrap();
    assert_eq!(identities.items.len(), 2);
    let identity: ManagedIdentity = serde_json::from_value(
        route(&format!("/v1/identities/{DEMO_IDENTITY_ID}"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(identity.alias, "forge-deploy-ssh");
    let trusts: Page<ServerTrust> =
        serde_json::from_value(route("/v1/server-trust/page").body.clone()).unwrap();
    assert_eq!(trusts.items.len(), 2);
    let trust: ServerTrust = serde_json::from_value(
        route(&format!("/v1/server-trust/{DEMO_TRUST_ID}"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(trust.alias, "git-example-host");
    let bindings: VmIdentityBindings = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/identities"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(bindings.bindings.len(), 1);

    let hardware: HardwareInventory =
        serde_json::from_value(route("/v1/hardware").body.clone()).unwrap();
    assert_eq!(hardware.devices.len(), 3);
    let vm_hw: VmHardware = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/hardware"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(vm_hw.devices.len(), 1);
    let hw_events: HardwareEventPage =
        serde_json::from_value(route("/v1/hardware/events").body.clone()).unwrap();
    assert_eq!(hw_events.events.len(), 1);

    let volumes: Vec<VolumeView> =
        serde_json::from_value(route(&format!("/v1/vms/{DEMO_VM_ID}/volumes")).body.clone())
            .unwrap();
    assert_eq!(volumes.len(), 1);
    let export: VmConfigExport =
        serde_json::from_value(route(&format!("/v1/vms/{DEMO_VM_ID}/config")).body.clone())
            .unwrap();
    assert!(export.toml.contains("sandbox-worker"));
    let plan: LaunchPlan = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/launch-plan"))
            .body
            .clone(),
    )
    .unwrap();
    assert!(!plan.calls.is_empty());
    let dir: GuestDirectory = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/directory"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(dir.entries.len(), 3);
    let serial: LogPage = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/logs?stream=serial"))
            .body
            .clone(),
    )
    .unwrap();
    assert!(!serial.text.is_empty());
    let net_events: NetworkEventList =
        serde_json::from_value(route(&format!("/v1/vms/{DEMO_VM_ID}/network")).body.clone())
            .unwrap();
    assert_eq!(net_events.events.len(), 4);
    assert!(
        net_events
            .events
            .iter()
            .any(|event| event.kind == NetworkEventKind::Tunnel)
    );
    let net_summary: NetworkSummary = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/network/summary"))
            .body
            .clone(),
    )
    .unwrap();
    assert!(net_summary.enabled);
    let asset_text: FileAssetText = serde_json::from_value(
        route(&format!("/v1/assets/{DEMO_ASSET_ID}/text"))
            .body
            .clone(),
    )
    .unwrap();
    assert!(asset_text.text.is_some());
    let source: ResourceSourceView = serde_json::from_value(
        route(&format!("/v1/assets/{DEMO_ASSET_REMOTE_ID}/source"))
            .body
            .clone(),
    )
    .unwrap();
    assert!(source.url.starts_with("https://"));
    let terminal: TerminalStatus = serde_json::from_value(
        route(&format!("/v1/vms/{DEMO_VM_ID}/terminal"))
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(terminal.state, firemage_wire::TerminalState::Available);
    let created_token: CreatedApiToken = serde_json::from_value(
        default
            .routes
            .iter()
            .find(|entry| entry.method == "POST" && entry.path == "/v1/apitokens")
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert!(created_token.token.starts_with("fm_tok_"));
}

#[test]
fn auth_member_update_and_error_scenarios_return_expected_states() {
    let signed_out = scenario("signed-out").unwrap().unwrap();
    let session: BrowserSession = serde_json::from_value(
        signed_out
            .routes
            .iter()
            .find(|entry| entry.path == "/v1/browser/session")
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert!(session.user.is_none());
    assert!(
        signed_out
            .routes
            .iter()
            .filter(|entry| entry.path != "/v1/browser/session")
            .all(|entry| entry.status == 401)
    );

    let session_err = scenario("session-error").unwrap().unwrap();
    assert!(session_err.routes.iter().all(|entry| entry.status == 503));

    let expired = scenario("session-expired").unwrap().unwrap();
    let exp_session: BrowserSession = serde_json::from_value(
        expired
            .routes
            .iter()
            .find(|entry| entry.path == "/v1/browser/session")
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert!(exp_session.user.is_some());
    assert!(
        expired
            .routes
            .iter()
            .filter(|entry| entry.path != "/v1/browser/session")
            .all(|entry| entry.status == 401)
    );

    let member = scenario("member").unwrap().unwrap();
    let member_session: BrowserSession = serde_json::from_value(
        member
            .routes
            .iter()
            .find(|entry| entry.path == "/v1/browser/session")
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert!(member_session.user.as_ref().is_some_and(|u| !u.admin));

    let update = scenario("update-available").unwrap().unwrap();
    let update_status: HostUpdateStatus = serde_json::from_value(
        update
            .routes
            .iter()
            .find(|entry| entry.path == "/v1/host/updates/status")
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert!(update_status.available);
    assert_eq!(update_status.version.as_deref(), Some("0.46.0"));

    let error = scenario("error").unwrap().unwrap();
    assert!(
        error
            .routes
            .iter()
            .filter(|entry| entry.path != "/v1/browser/session")
            .all(|entry| entry.status == 503)
    );

    let stopped = scenario("vm-stopped").unwrap().unwrap();
    let stopped_vm: Vm = serde_json::from_value(
        stopped
            .routes
            .iter()
            .find(|entry| entry.path == format!("/v1/vms/{DEMO_VM_ID}"))
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(stopped_vm.state, VmState::Stopped);

    let shell = scenario("web-shell").unwrap().unwrap();
    let sessions: Vec<ShellSession> = serde_json::from_value(
        shell
            .routes
            .iter()
            .find(|entry| {
                entry.method == "GET"
                    && entry.path == format!("/v1/vms/{DEMO_VM_ID}/shell/sessions")
            })
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(sessions.len(), 1);
    let added: Vec<ShellSessionDefinition> = serde_json::from_value(
        shell
            .routes
            .iter()
            .find(|entry| entry.path == format!("/v1/vms/{DEMO_VM_ID}/shell/added-sessions"))
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    assert_eq!(added.len(), 1);

    let edge = scenario("edge-states").unwrap().unwrap();
    assert!(edge.routes.iter().any(|entry| entry.method == "POST"
        && entry.path == "/v1/apitokens"
        && entry.body_contains.is_some()));
}
