#![allow(unsafe_code)]
use super::inner::child;
use crate::bundle::{Staged, bundle_manifest};
use crate::control::{
    SESSION_UID, clean_environment, ensure_running, install_handlers, is_root, own_session,
    stop_group, stop_signal,
};
use crate::error::{Failure, Outcome};
use crate::jsonio::atomic_json;
use crate::matrix::{SHARD_SCHEMA, Selection};
use crate::report::{MAX_REPORT, bounded};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// What `firemage-bench run` was asked to do.
pub struct RunArgs {
    pub bundle: PathBuf,
    pub results: PathBuf,
    pub fixtures: PathBuf,
    pub selection: Selection,
    pub parent_netns: Option<String>,
    /// The prepared guest host description, set only inside the namespace for the guests shard.
    pub guest_host: Option<PathBuf>,
}

const CHILD_BUDGET: Duration = Duration::from_secs(100 * 60);

/// Verifies and stages the bundle, then re-executes the staged harness in private namespaces as root.
pub fn run(args: RunArgs) -> i32 {
    install_handlers();
    let outcome = (|| -> Outcome<i32> {
        args.selection.ensure_valid()?;
        let manifest = bundle_manifest(&args.bundle)?;
        if let Some(netns) = &args.parent_netns {
            return child(
                &args.bundle,
                &args.results,
                &args.fixtures,
                &args.selection,
                netns,
                &manifest,
                args.guest_host.as_deref(),
            );
        }
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == SESSION_UID {
            return Err(Failure::failed(
                "benchmark staging owner must differ from the session identity",
            ));
        }
        let staged = Staged::create(&args.bundle, &manifest, Path::new("/var/tmp"))?;
        let prepared = (args.selection.shard == "guests")
            .then(|| prepare_guest_host(&staged))
            .transpose();
        let code = prepared.and_then(|prepared| {
            let description = prepared
                .as_ref()
                .map(|_| staged.root.join("guest-host.json"));
            let code = supervise(&args, &staged.bundle, description.as_deref());
            let closed = prepared.map_or(Ok(()), |host| {
                host.close().map_err(|error| {
                    Failure::failed(format!("prepared guest host kept: {error:#}"))
                })
            });
            code.and_then(|code| closed.map(|()| code))
        });
        if let Err(error) = &code
            && error
                .message
                .starts_with("namespace process-group cleanup failed")
        {
            return Err(Failure::failed(format!(
                "{}; retained staged bundle: {}",
                error.message,
                staged.root.display()
            )));
        }
        let removed = staged.remove();
        let code = code?;
        removed?;
        ensure_running()?;
        Ok(code)
    })();
    match outcome {
        Ok(code) => code,
        Err(error) => {
            record_failure(&args, &error);
            eprintln!("Benchmark failed: {error}");
            1
        }
    }
}

fn supervise(args: &RunArgs, bundle: &Path, guest_host: Option<&Path>) -> Outcome<i32> {
    let netns = fs::read_link("/proc/self/ns/net")?;
    let selection = &args.selection;
    let mut inner: Vec<String> = [
        "unshare",
        "--net",
        "--mount",
        "--pid",
        "--fork",
        "--mount-proc",
    ]
    .map(String::from)
    .to_vec();
    inner.extend([
        bundle.join("firemage-bench").to_string_lossy().into_owned(),
        "run".into(),
        "--confirm".into(),
    ]);
    for (flag, value) in [
        ("--bundle", bundle.to_string_lossy().into_owned()),
        ("--results", args.results.to_string_lossy().into_owned()),
        ("--fixtures", args.fixtures.to_string_lossy().into_owned()),
        ("--parent-netns", netns.to_string_lossy().into_owned()),
        ("--shard", selection.shard.clone()),
        ("--case", selection.case.clone()),
        ("--mode", selection.mode.as_str().into()),
        ("--revision", selection.revision.as_str().into()),
    ] {
        inner.extend([flag.to_owned(), value]);
    }
    if let Some(path) = guest_host {
        inner.extend([
            "--guest-host".to_owned(),
            path.to_string_lossy().into_owned(),
        ]);
    }
    // One malloc arena per thread would exhaust the child's 2 GiB address-space limit.
    let mut environment: Vec<(String, String)> = clean_environment()
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    environment.push(("MALLOC_ARENA_MAX".into(), "2".into()));
    let mut command = if is_root() {
        let mut command = Command::new(&inner[0]);
        command.args(&inner[1..]);
        command
    } else {
        let mut command = Command::new("sudo");
        command
            .args(["-n", "env", "-i"])
            .args(
                environment
                    .iter()
                    .map(|(key, value)| format!("{key}={value}")),
            )
            .args(&inner);
        command
    };
    command.env_clear().envs(environment).current_dir(bundle);
    own_session(&mut command);
    let mut process = command.spawn()?;
    let deadline = Instant::now() + CHILD_BUDGET;
    let waited = loop {
        match process.try_wait() {
            // A signal-ended child wrote no final report, so it is a controller failure.
            Ok(Some(status)) => {
                break status.code().ok_or_else(|| {
                    Failure::failed(format!(
                        "namespace child ended without an exit code: {status}"
                    ))
                });
            }
            Ok(None) if stop_signal().is_some() => {
                break Err(Failure::failed(
                    "benchmark stopped while the namespace child ran",
                ));
            }
            Ok(None) if Instant::now() >= deadline => {
                break Err(Failure::timeout(
                    "namespace child exceeded its 100-minute budget",
                ));
            }
            Ok(None) => sleep(Duration::from_millis(200)),
            Err(error) => break Err(error.into()),
        }
    };
    if let Err(error) = stop_group(&mut process, Duration::from_secs(10)) {
        return Err(Failure::failed(format!(
            "namespace process-group cleanup failed: {error}"
        )));
    }
    waited
}

/// Keeps whatever evidence the child wrote and marks the run failed with the controller's error.
fn record_failure(args: &RunArgs, error: &Failure) {
    let path = args.results.join("performance.json");
    let mut failure = fs::read(&path).ok().and_then(|data| serde_json::from_slice::<Value>(&data).ok()).unwrap_or_else(|| {
        let mut base = json!({"schema": 1, "shard": args.selection.shard, "shard_schema": SHARD_SCHEMA, "profile": "full-v1", "records": []});
        if let (Some(base), Ok(Value::Object(metadata))) = (base.as_object_mut(), args.selection.metadata()) {
            base.extend(metadata);
        }
        base
    });
    failure["status"] = json!("failed");
    failure["controller_error"] = json!(bounded(&error.label(), 4096));
    if !args.selection.case.is_empty() {
        failure["selected_status"] = json!("failed");
    }
    if let Some(number) = stop_signal() {
        failure["stop_signal"] = json!(number);
    }
    let _ = fs::create_dir_all(&args.results);
    let _ = atomic_json(&path, &failure, MAX_REPORT);
}

/// Prepares the real-guest host while the network is still reachable: pinned Firecracker, kernel and rootfs.
fn prepare_guest_host(staged: &Staged) -> Outcome<firemage_test_host::host::Host> {
    let inputs = firemage_test_host::host::HostInputs {
        tag: "bench",
        firemage: &staged.bundle.join("firemage"),
        guest_helper: &staged.bundle.join("firemage-guest"),
        version: env!("CARGO_PKG_VERSION"),
        guest_files: &[],
    };
    let host = firemage_test_host::host::Host::prepare(&inputs)
        .map_err(|error| Failure::failed(format!("{error:#}")))?;
    let description = crate::guests::describe(&host);
    if let Err(error) = fs::write(
        staged.root.join("guest-host.json"),
        serde_json::to_vec(&description)?,
    ) {
        let _ = host.close();
        return Err(error.into());
    }
    Ok(host)
}
