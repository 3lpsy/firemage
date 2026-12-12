//! The job-account side: validate the request, run every case in one root session under `sudo`
//! with a deadline, and write the results forge-ci seals.

use crate::cases::CASES;
use firemage_test_host::lane::{Request, Results, run_privileged};
use std::{ffi::OsString, path::Path, process::ExitCode, time::Duration};

// The gate allows 5400 s and keeps 120 s for its seal. The session stops starting work after
// BUDGET, disposal gets DISPOSAL, and a further 300 s SIGTERM grace still ends inside the gate.
pub const BUDGET: Duration = Duration::from_secs(3600);
pub const DISPOSAL: Duration = Duration::from_secs(900);
/// Where `harness.files` stages the candidate host, guest helper, and hardware kernel.
pub const HOST_BUNDLE_PATH: &str = "bin/firemage";
pub const GUEST_BUNDLE_PATH: &str = "bin/firemage-guest";
pub const HARDWARE_KERNEL_BUNDLE_PATH: &str = "kernels/firemage-hardware-kernel";

pub fn run(path: &Path) -> ExitCode {
    let request = match Request::read(path, CASES) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("firemage-acceptance: {error}");
            return ExitCode::from(2);
        }
    };
    let (outcomes, is_host_clean) = match session(&request) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("firemage-acceptance: {error:#}");
            (Vec::new(), false)
        }
    };
    let results = Results::new(&request.inventory, &outcomes, is_host_clean);
    if let Err(error) = results.write(&request.results_path) {
        eprintln!("firemage-acceptance: {error}");
        return ExitCode::FAILURE;
    }
    if results.is_success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Validates that `bundle_root` contains every file required by the requested `inventory`.
pub(crate) fn ensure_bundle_files(bundle_root: &Path, inventory: &[String]) -> anyhow::Result<()> {
    let mut required = vec![
        bundle_root.join(HOST_BUNDLE_PATH),
        bundle_root.join(GUEST_BUNDLE_PATH),
    ];
    if inventory.iter().any(|case| case == "hardware") {
        required.push(bundle_root.join(HARDWARE_KERNEL_BUNDLE_PATH));
    }
    if inventory.iter().any(|case| case == "kernel-tests") {
        required.extend(
            crate::cases::KERNEL_TEST_BINS
                .iter()
                .map(|relative| bundle_root.join(relative)),
        );
    }
    for path in required {
        anyhow::ensure!(path.is_file(), "the bundle lacks {}", path.display());
    }
    Ok(())
}

fn session(
    request: &Request,
) -> anyhow::Result<(Vec<(String, firemage_test_host::lane::Outcome)>, bool)> {
    ensure_bundle_files(&request.bundle_root, &request.inventory)?;
    let host = request.bundle_root.join(HOST_BUNDLE_PATH);
    let guest = request.bundle_root.join(GUEST_BUNDLE_PATH);
    let program = std::env::current_exe()?;
    let arguments: Vec<OsString> = vec![
        "session".into(),
        "--firemage".into(),
        host.into(),
        "--guest".into(),
        guest.into(),
        "--bundle-root".into(),
        request.bundle_root.clone().into(),
        "--cases".into(),
        request.inventory.join(",").into(),
        "--budget-seconds".into(),
        BUDGET.as_secs().to_string().into(),
    ];
    run_privileged(&program, &arguments, BUDGET + DISPOSAL)
}
