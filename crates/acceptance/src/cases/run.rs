//! Case dispatch and the session wrapper that turns a scenario into a pass and cleanup verdict.

use firemage_test_host::{
    cleanup,
    host::{Host, IdRange, SessionSlot},
    lane::Outcome,
    session::Session,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

/// Every case this harness can run, in the order the gate's inventory lists them.
pub const CASES: &[&str] = &[
    "firecracker",
    "cli",
    "lifecycle",
    "network",
    "services",
    "mounts",
    "snapshots",
    "credentials",
    "ssh",
    "oci",
    "shell",
    "hardware",
    "kernel-tests",
];
/// Where the shared root filesystem carries this binary for guest-side checks.
pub const PROBE: &str = "/usr/local/bin/fm-probe";
/// Every dummy link a case creates starts with this, so the leftover scan finds survivors.
pub const LINK_PREFIX: &str = "fmacc";

/// Runs one case in a disjoint `slot`; panics fail it and scoped survivors fail its cleanup.
pub fn run(host: &Host, bundle_root: &Path, case: &str, slot: SessionSlot) -> Outcome {
    let failed = Outcome {
        is_passed: false,
        is_cleaned: true,
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| match case {
        "firecracker" => super::firecracker::run(host),
        "cli" => with_session(host, case, slot, super::cli::run),
        "lifecycle" => with_session(host, case, slot, super::lifecycle::run),
        "network" => with_session(host, case, slot, super::network::run),
        "services" => with_session(host, case, slot, super::services::run),
        "mounts" => with_session(host, case, slot, super::mounts::run),
        "snapshots" => with_session(host, case, slot, super::snapshots::run),
        "credentials" => with_session(host, case, slot, super::credentials::run),
        "ssh" => with_session(host, case, slot, super::ssh::run),
        "oci" => with_session(host, case, slot, super::oci::run),
        "shell" => with_session(host, case, slot, super::shell::run),
        "hardware" => {
            let kernel = bundle_root.join(crate::lane::HARDWARE_KERNEL_BUNDLE_PATH);
            with_session(host, case, slot, |session| {
                super::hardware::run(session, &kernel)
            })
        }
        "kernel-tests" => super::kernel_tests::run(host, bundle_root),
        _ => failed,
    }))
    .unwrap_or(failed);
    let (root, ids, link_prefix) = match case {
        "firecracker" => (
            host.root.join("firecracker-boot"),
            IdRange { base: 0, count: 0 },
            None,
        ),
        "kernel-tests" => (
            host.root.join("kernel-tests"),
            IdRange { base: 0, count: 0 },
            None,
        ),
        "network" => (
            host.root.join("sessions").join(case),
            slot.ids,
            Some(super::egress::NETWORK_LINK_PREFIX),
        ),
        _ => (host.root.join("sessions").join(case), slot.ids, None),
    };
    let leftovers = cleanup::leftovers_for(&root, ids, link_prefix);
    if !leftovers.is_empty() {
        eprintln!("{case} left behind: {}", leftovers.join(", "));
    }
    Outcome {
        is_cleaned: outcome.is_cleaned && leftovers.is_empty(),
        ..outcome
    }
}

/// Runs `scenario` on a fresh server session and disposes the session whatever happened.
pub fn with_session(
    host: &Host,
    name: &str,
    slot: SessionSlot,
    scenario: impl FnOnce(&mut Session<'_>) -> anyhow::Result<()>,
) -> Outcome {
    let mut session = match Session::start_in(host, name, slot) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("{name}: the session did not start: {error:#}");
            return Outcome {
                is_passed: false,
                is_cleaned: !host.root.join("sessions").join(name).exists(),
            };
        }
    };
    let result = match catch_unwind(AssertUnwindSafe(|| scenario(&mut session))) {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!("the scenario panicked")),
    };
    if let Err(error) = &result {
        eprintln!("{name} failed: {error:#}");
        session.diagnostics();
    }
    let cleanup = session.close();
    if let Err(error) = &cleanup {
        eprintln!("{name} cleanup failed: {error:#}");
    }
    Outcome {
        is_passed: result.is_ok(),
        is_cleaned: cleanup.is_ok(),
    }
}

/// Fails with `message` unless `condition` holds; scenarios read as a list of claims.
pub fn ensure(condition: bool, message: impl FnOnce() -> String) -> anyhow::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(anyhow::anyhow!(message()))
    }
}
