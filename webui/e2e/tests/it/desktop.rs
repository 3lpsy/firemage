use crate::journeys;
use crate::support::Harness;

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn vm_image_update_dialogs() -> anyhow::Result<()> {
    let harness = Harness::new("image-updates").await?;
    let result = Harness::guarded(journeys::image_updates(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI and Chromium; run just cargo-e2e"]
async fn rum_sends_scrubbed_events_for_the_signed_in_id_only() -> anyhow::Result<()> {
    let harness = Harness::new("rum").await?;
    let result = Harness::guarded(journeys::rum(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI and Chromium; run just cargo-e2e"]
async fn asset_replacement_reload_hides_stale_editor() -> anyhow::Result<()> {
    let harness = Harness::new("asset-reload").await?;
    let result = Harness::guarded(journeys::asset_replacement_reload(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI and Chromium; run just cargo-e2e"]
async fn remote_asset_replacement_keeps_pending_work_and_retries() -> anyhow::Result<()> {
    let harness = Harness::new("remote-assets-recovery").await?;
    let result = Harness::guarded(journeys::remote_asset_replacement_recovery(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI and Chromium; run just cargo-e2e"]
async fn remote_asset_authentication_and_attachment_policies() -> anyhow::Result<()> {
    let harness = Harness::new("remote-assets").await?;
    let result = Harness::guarded(journeys::remote_assets(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn root_disk_capacity_editing() -> anyhow::Result<()> {
    let harness = Harness::new("root-disk").await?;
    let result = Harness::guarded(journeys::root_disk(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn vm_actions_recover_from_lost_network_responses() -> anyhow::Result<()> {
    let harness = Harness::new("vm-action-recovery").await?;
    let result = Harness::guarded(journeys::vm_action_recovery(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn vm_tabs_and_shell_sessions_remember_selection() -> anyhow::Result<()> {
    let harness = Harness::new("vm-tab-memory").await?;
    let result = Harness::guarded(journeys::vm_tab_memory(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn pagination_rows_control_matches_size_after_reload() -> anyhow::Result<()> {
    let harness = Harness::new("pagination-size-reload").await?;
    let result = Harness::guarded(journeys::pagination_size_reload(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn pagination_and_external_stopping_observation() -> anyhow::Result<()> {
    let harness = Harness::new("pagination-stopping").await?;
    let result = Harness::guarded(journeys::pagination_and_external_stop(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn guest_agent_policy_and_memory_management() -> anyhow::Result<()> {
    let harness = Harness::new("guest-agent-memory").await?;
    let result = Harness::guarded(journeys::guest_agent_and_memory(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn hardware_inventory_live_grants_and_activity() -> anyhow::Result<()> {
    let harness = Harness::new("hardware").await?;
    let result = Harness::guarded(journeys::hardware(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn ipv6_and_dual_stack_forms() -> anyhow::Result<()> {
    let harness = Harness::new("ipv6").await?;
    let result = Harness::guarded(journeys::ipv6(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn kernel_catalog_and_vm_selection() -> anyhow::Result<()> {
    let harness = Harness::new("kernels").await?;
    let result = Harness::guarded(journeys::kernels(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn vm_and_network_management() -> anyhow::Result<()> {
    let harness = Harness::new("vm-network").await?;
    let result = Harness::guarded(journeys::resources(&harness)).await;
    harness.complete(result).await
}
#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn users_tokens_and_session_boundaries() -> anyhow::Result<()> {
    let harness = Harness::new("access").await?;
    let result = Harness::guarded(journeys::access(&harness)).await;
    harness.complete(result).await
}
#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn configuration_navigation_and_conflicts() -> anyhow::Result<()> {
    let harness = Harness::new("configuration").await?;
    let result = Harness::guarded(journeys::configuration(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn oidc_provider_login_and_account_binding() -> anyhow::Result<()> {
    let harness = Harness::oidc("oidc").await?;
    let result = Harness::guarded(journeys::oidc(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn oidc_confidential_client_authentication() -> anyhow::Result<()> {
    let harness = Harness::oidc_confidential("oidc-confidential").await?;
    let result = Harness::guarded(journeys::oidc(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn egress_secrets_and_boot_inputs() -> anyhow::Result<()> {
    let harness = Harness::new("egress").await?;
    let result = Harness::guarded(journeys::egress(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn asset_library_and_vm_attachments() -> anyhow::Result<()> {
    let harness = Harness::new("assets").await?;
    let result = Harness::guarded(journeys::assets(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn asset_text_editing_and_conflicts() -> anyhow::Result<()> {
    let harness = Harness::new("asset-editor").await?;
    let result = Harness::guarded(journeys::asset_editor(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn vm_create_and_edit_complete_configuration() -> anyhow::Result<()> {
    let harness = Harness::new("vm-form").await?;
    let result = Harness::guarded(journeys::vm_form(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn vm_export_import_and_duplicate() -> anyhow::Result<()> {
    let harness = Harness::new("vm-transfer").await?;
    let result = Harness::guarded(journeys::transfer(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn snapshot_catalog_and_guest_files() -> anyhow::Result<()> {
    let harness = Harness::new("snapshots").await?;
    let result = Harness::guarded(journeys::snapshots(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn job_type_history_and_overrides() -> anyhow::Result<()> {
    let harness = Harness::new("job-runs").await?;
    let result = Harness::guarded(journeys::job_runs(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn network_monitoring_tab_form_and_networks() -> anyhow::Result<()> {
    let harness = Harness::new("network-monitoring").await?;
    let result = Harness::guarded(journeys::network_monitoring(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn mount_catalog_providers_and_vm_attachments() -> anyhow::Result<()> {
    let harness = Harness::mounts("mounts").await?;
    let result = Harness::guarded(journeys::mounts(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn service_maps_editor_attachments_and_monitoring() -> anyhow::Result<()> {
    let harness = Harness::new("services").await?;
    let result = Harness::guarded(journeys::services(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn unix_tunnel_destinations() -> anyhow::Result<()> {
    let harness = Harness::unix_tunnels("unix-tunnels").await?;
    let result = Harness::guarded(journeys::unix_tunnels(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn credentials_navigation_and_stale_vm_grants() -> anyhow::Result<()> {
    let harness = Harness::new("credentials").await?;
    let result = Harness::guarded(journeys::credentials(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn responsive_phone_routes_and_terminal() -> anyhow::Result<()> {
    let harness = Harness::new("responsive").await?;
    let result = Harness::guarded(journeys::responsive(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn vault_secret_sources_and_revision_conflicts() -> anyhow::Result<()> {
    let harness = Harness::new("vault-secrets").await?;
    let result = Harness::guarded(journeys::vault_secrets(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires built UI, Firemage, Chromium and chromedriver"]
async fn signed_update_dialog_and_stopped_vm_gate() -> anyhow::Result<()> {
    let harness = Harness::new("host-updater").await?;
    let result = Harness::guarded(journeys::updater(&harness)).await;
    harness.complete(result).await
}

#[tokio::test]
#[ignore = "requires the built UI, Firemage binary, Chromium and chromedriver; run just cargo-e2e"]
async fn vm_logs_filters_tail_and_clear() -> anyhow::Result<()> {
    let harness = Harness::new("vm-logs").await?;
    let result = Harness::guarded(journeys::vm_logs(&harness)).await;
    harness.complete(result).await
}
