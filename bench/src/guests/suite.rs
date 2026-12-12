use super::fixture::{GuestHost, load};
use crate::control::{ensure_running, install_handlers, stop_signal};
use crate::corpus::{tree, write_file};
use crate::error::{Failure, Outcome};
use crate::jsonio::{atomic_json, digest};
use crate::metrics::{Root, Sampler};
use crate::report::{MAX_REPORT, distribution};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// The guest workload: proves its read-only mount, mirrors pings and verifies each control token.
pub const WORKLOAD: &str = r#"set -eu
if { printf forbidden > /workspace/forbidden; } 2>/tmp/readonly-error; then
    echo BENCH_READ_ONLY_FAILED
    exit 1
fi
grep -q 'Read-only file system' /tmp/readonly-error
echo BENCH_READ_ONLY_OK
last=''
ping=''
while :; do
    request=$(cat /control/ping 2>/dev/null || true)
    if [ -n "$request" ] && [ "$request" != "$ping" ]; then
        printf '%s' "$request" >/out/ping
        ping=$request
    fi
    token=$(cat /control/request 2>/dev/null || true)
    if [ -n "$token" ] && [ "$token" != "$last" ]; then
        if (cd /workspace && sha256sum -c /control/expected.sha256 >/dev/null 2>&1); then
            (cd /workspace && find . -type f | sed 's,^./,,' | sort) >/tmp/actual-paths
            cut -c67- /control/expected.sha256 | sort >/tmp/expected-paths
            if cmp -s /tmp/actual-paths /tmp/expected-paths; then
                printf '%s' "$token" >/out/current
                sync
                printf 'BENCH_VERIFIED_%s\n' "$token"
                last=$token
            fi
        fi
    fi
    if [ -n "$last" ] && [ "$(cat /out/current)" != "$last" ]; then
        echo BENCH_HOST_WRITE_REACHED_GUEST
        exit 1
    fi
    sleep 0.1
done
"#;

/// Polls `predicate` every 100 ms until it yields a value or `seconds` pass.
pub fn wait_for<T>(seconds: u64, mut predicate: impl FnMut() -> Outcome<Option<T>>) -> Outcome<T> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        ensure_running()?;
        if let Some(value) = predicate()? {
            return Ok(value);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(Failure::timeout(
        "guest benchmark condition did not become true",
    ))
}

/// Publishes a manifest of the source tree and a new request token to the control mount.
fn control(host: &GuestHost<'_>, source: &Path, directory: &Path, token: &str) -> Outcome<()> {
    let mut files = Vec::new();
    let mut pending = vec![source.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(&current)? {
            let path = entry?.path();
            if fs::symlink_metadata(&path)?.is_dir() {
                pending.push(path)
            } else {
                files.push(path)
            }
        }
    }
    files.sort();
    let mut lines = String::new();
    for path in files {
        let relative = path
            .strip_prefix(source)
            .map_err(|_| Failure::failed("guest corpus path escaped its source"))?;
        lines += &format!("{}  {}\n", digest(&path)?, relative.to_string_lossy());
    }
    let temporary = directory.join(".next");
    fs::write(&temporary, lines)?;
    host.own(&temporary)?;
    fs::rename(&temporary, directory.join("expected.sha256"))?;
    fs::write(directory.join("request"), token)?;
    host.own(directory)
}

fn await_marker(
    host: &GuestHost<'_>,
    vms: &[String],
    token: &str,
    before: Option<&[usize]>,
) -> Outcome<()> {
    let marker = format!("BENCH_VERIFIED_{token}");
    wait_for(180, || {
        let mut verified = true;
        for (index, vm) in vms.iter().enumerate() {
            let console = host.console(vm)?;
            if console.contains("BENCH_READ_ONLY_FAILED")
                || console.contains("BENCH_HOST_WRITE_REACHED_GUEST")
            {
                return Err(Failure::failed(
                    "real guest violated mount destination protection or authority",
                ));
            }
            let count = console.lines().filter(|line| *line == marker).count();
            verified &= count > before.map_or(0, |before| before[index]);
        }
        Ok(verified.then_some(()))
    })
}

/// Runs the six real-guest cases on the prepared host and writes `guest-performance.json`.
pub fn run_guests(description: &Path, results: &Path) -> i32 {
    install_handlers();
    let mut output =
        json!({"schema": 1, "mode": "real-firecracker", "status": "failed", "cases": []});
    let outcome = load(description).and_then(|host| {
        let guest = GuestHost::open(&host)?;
        let measured = cases(&guest, &mut output);
        let closed = guest.close(results);
        measured.and(closed)
    });
    if let Err(error) = &outcome {
        output["error"] = json!(error.message);
    } else if stop_signal().is_none() {
        output["status"] = json!("passed");
    }
    if let Some(number) = stop_signal() {
        output["status"] = json!("failed");
        output["stop_signal"] = json!(number);
    }
    let written = atomic_json(&results.join("guest-performance.json"), &output, MAX_REPORT);
    i32::from(outcome.is_err() || written.is_err() || output["status"] != "passed")
}

pub(super) fn record(output: &mut Value, case: Value) -> Outcome<()> {
    output["cases"]
        .as_array_mut()
        .ok_or_else(|| Failure::failed("guest report lacks its cases list"))?
        .push(case);
    Ok(())
}

fn cases(host: &GuestHost<'_>, output: &mut Value) -> Outcome<()> {
    let (source_id, source) = host.mount("bench-input")?;
    let (control_id, commands) = host.mount("bench-control")?;
    tree(&source, 512, 64 * 1024, false, false, false)?;
    host.own(&source)?;
    control(host, &source, &commands, "cold")?;
    let (mut vms, mut outputs) = (Vec::new(), Vec::new());
    for index in 0..2 {
        let (output_id, directory) = host.mount(&format!("bench-output-{index}"))?;
        outputs.push(directory);
        let mounts = json!([
            {"mount_id": source_id, "guest_path": "/workspace", "startup": "blocking", "direction": "host-to-vm", "read_only": true},
            {"mount_id": control_id, "guest_path": "/control", "startup": "blocking", "direction": "host-to-vm", "read_only": true},
            {"mount_id": output_id, "guest_path": "/out", "startup": "blocking", "direction": "vm-to-host", "read_only": true}]);
        vms.push(host.define(&format!("mount-bench-{index}"), WORKLOAD, &mounts)?);
    }
    let sampler = Sampler::start(
        vec![Root {
            pid: host.server_pid()?,
            role: "daemon".into(),
            start: None,
        }],
        Some(host.data_dir()),
        None,
    );
    let started = Instant::now();
    super::cases::start_all(host, &vms)?;
    await_marker(host, &vms, "cold", None)?;
    record(
        output,
        json!({"name": "guest-cold", "wall_ns": started.elapsed().as_nanos() as u64, "processes": sampler.finish()?, "payload_bytes": 32u64 << 20}),
    )?;
    let mut samples = Vec::new();
    for ordinal in 0..20u64 {
        write_file(
            &source.join(format!("d0000/f{ordinal:06}")),
            4096,
            200_000 + ordinal,
            false,
        )?;
        let started = Instant::now();
        let token = format!("edit-{ordinal}");
        control(host, &source, &commands, &token)?;
        await_marker(host, &vms, &token, None)?;
        samples.push(started.elapsed().as_nanos() as u64);
    }
    record(
        output,
        json!({"name": "guest-interactive", "samples_ns": samples, "latency": distribution(&samples),
        "scope": "edit completion to guest verified marker, includes controller manifest hashing and publication"}),
    )?;
    super::cases::sharing_and_authority(
        host, output, &source_id, &source, &commands, &vms, &outputs,
    )?;
    super::cases::restart(host, output, &vms)?;
    output["api_samples"] = json!(host.api_samples());
    let gets: Vec<u64> = host
        .api_samples()
        .iter()
        .filter(|sample| sample["method"] == "GET")
        .filter_map(|sample| sample["wall_ns"].as_u64())
        .collect();
    output["api_latency"] = distribution(&gets);
    ensure_running()
}

pub(super) fn control_token(
    host: &GuestHost<'_>,
    source: &Path,
    commands: &Path,
    token: &str,
) -> Outcome<()> {
    control(host, source, commands, token)
}

pub(super) fn marker(
    host: &GuestHost<'_>,
    vms: &[String],
    token: &str,
    before: Option<&[usize]>,
) -> Outcome<()> {
    await_marker(host, vms, token, before)
}
