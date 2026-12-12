use crate::control::{clean, ensure_running, own_session, stop_group, stop_signal};
use crate::error::{Failure, Outcome};
use crate::matrix::GUEST_CASES;
use crate::report::{progress, progress_deadline};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

const GUEST_BUDGET: Duration = Duration::from_secs(1800);

/// Runs the real-guest suite as its own supervised process group and checks its six cases.
pub fn run_guest_suite(bundle: &Path, guest_host: &Path, results: &Path) -> Outcome<(bool, Value)> {
    let deadline = Instant::now() + GUEST_BUDGET;
    progress(Some("guests"), json!({}));
    progress_deadline(Some(deadline));
    let log = fs::File::create(results.join("bench-guests.log"))?;
    let mut command = clean(bundle.join("firemage-bench"));
    command
        .arg("guests")
        .arg("--confirm")
        .arg("--host")
        .arg(guest_host)
        .arg("--results")
        .arg(results)
        .stdout(log.try_clone()?)
        .stderr(log)
        // One arena per thread would exhaust the inherited 2 GiB address-space limit.
        .env("MALLOC_ARENA_MAX", "2");
    let mut process = own_session(&mut command).spawn()?;
    let code = loop {
        if let Some(status) = process.try_wait()? {
            break status.code().unwrap_or(1);
        }
        if stop_signal().is_some() || Instant::now() >= deadline {
            break 1;
        }
        sleep(Duration::from_millis(200));
    };
    stop_group(&mut process, Duration::from_secs(10))?;
    progress_deadline(None);
    ensure_running()?;
    let path = results.join("guest-performance.json");
    let guests = match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data)
            .map_err(|error| Failure::failed(format!("invalid guest evidence: {error}")))?,
        Err(_) => json!({"status": "failed", "error": "guest entrypoint did not write evidence"}),
    };
    let names: Vec<&str> = guests["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|case| case["name"].as_str())
        .collect();
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    let expected: BTreeSet<&str> = GUEST_CASES.into_iter().collect();
    let passed = code == 0
        && guests["status"] == "passed"
        && names.len() == GUEST_CASES.len()
        && unique == expected;
    Ok((passed, guests))
}
