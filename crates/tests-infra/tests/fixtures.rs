#[test]
fn socks_upstream_fixture_observes_authentication_and_control_loss() {
    run("socks_fixture.py");
}

#[test]
fn shared_raw_guest_fixture_preserves_privileged_control_boot() {
    run("fixtures.py");
}

#[test]
fn private_guest_fixture_preserves_public_runtime_access_and_private_modes() {
    run("fixture_runtime.py");
}

#[test]
fn mount_fixtures_require_current_userdata_before_named_user_shells() {
    run("mount_readiness.py");
}

#[test]
fn mount_crash_fixture_identifies_the_payload_and_requires_a_live_terminal() {
    run("mount_worker_identity.py");
}

#[test]
fn synthetic_guest_accounts_require_valid_bytes_and_durable_setup_before_ready() {
    run("accounts.py");
}

#[test]
fn live_sqlite_snapshots_preserve_deadlines_and_exact_lease_observations() {
    run("sqlite_snapshots.py");
}

#[test]
fn routing_transition_guests_require_the_exact_catalog_before_start() {
    run("routing_fixtures.py");
}

#[test]
fn routing_transitions_retire_exact_routes_before_disabling_the_link() {
    run("routing_transitions.py");
}

#[test]
fn routing_cancellation_requires_idle_admission_and_pins_the_original_vmm() {
    run("routing_cancellation.py");
}

#[test]
fn foreign_route_fixture_preserves_authority_across_carrier_loss() {
    run("routing_foreign_route.py");
}

#[test]
fn pending_routing_fixture_requires_listener_restoration_before_reopening() {
    run("routing_pending.py");
}

#[test]
fn guest_udp_readiness_requires_bound_sockets() {
    run("udp_readiness.py");
}

#[test]
fn services_failure_evidence_bounds_processes_and_reads_only_the_current_trusted_run() {
    run("services_evidence.py");
}

#[test]
fn synthetic_usb_peripheral_keeps_iso_framing_and_observations_consistent() {
    run("usbip_fixture.py");
}

#[test]
fn vendor_fixture_bounds_controls_and_retains_failed_cleanup() {
    run("functionfs_fixture.py");
}

#[test]
fn raw_usb_fixture_checks_vm_identity_and_cleans_partial_guests() {
    run("raw_usb_fixture.py");
}

#[test]
fn raw_usb_network_tracks_renames_and_preserves_cleanup_failures() {
    run("raw_usb_network.py");
}

#[test]
fn raw_usb_hotplug_requires_atomic_rejection_of_unavailable_observations() {
    run("raw_usb_hotplug.py");
}

#[test]
fn raw_usb_recovery_requires_fresh_devices_and_retains_failure_evidence() {
    run("raw_usb_recovery.py");
}

fn run(name: &str) {
    let output = std::process::Command::new("python3")
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(name),
        )
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn infrastructure_progress_flushes_stages_and_preserves_original_failures() {
    run("progress.py");
}
