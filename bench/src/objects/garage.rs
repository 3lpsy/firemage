use super::proxy::{CountingProxy, verify_garage};
use super::sigv4::signed_request;
use super::store::{BUCKET, access_key, secret_key};
use crate::control::{clean, own_session, pause, stop_group};
use crate::corpus::tree;
use crate::error::Outcome;
use crate::fail;
use crate::jsonio::digest;
use crate::matrix::Case;
use crate::metrics::{Root, Sampler};
use crate::oracle::{Options, snapshot};
use crate::scenarios::{Phase, Roots, validate_reopened};
use crate::session::Session;
use serde_json::{Value, json};
use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// Two free loopback ports, held until the config naming them is written.
fn reserve_ports() -> Outcome<(u16, u16)> {
    let (rpc, api) = (
        TcpListener::bind(("127.0.0.1", 0))?,
        TcpListener::bind(("127.0.0.1", 0))?,
    );
    Ok((rpc.local_addr()?.port(), api.local_addr()?.port()))
}

fn spawn(executable: &Path, directory: &Path, log: &Path) -> Outcome<(Child, u16)> {
    let (rpc, api) = reserve_ports()?;
    let config = directory.join("garage.toml");
    let dir = directory.display();
    fs::write(
        &config,
        format!(
            "metadata_dir = \"{dir}/metadata\"\ndata_dir = \"{dir}/data\"\ndb_engine = \"sqlite\"\nreplication_factor = 1\n\
         rpc_bind_addr = \"127.0.0.1:{rpc}\"\nrpc_public_addr = \"127.0.0.1:{rpc}\"\nrpc_secret = \"{}\"\n\
         [s3_api]\ns3_region = \"garage\"\napi_bind_addr = \"127.0.0.1:{api}\"\n",
            "a".repeat(64)
        ),
    )?;
    let output = fs::File::create(log)?;
    let mut command = clean(executable);
    command
        .arg("-c")
        .arg(&config)
        .args(["server", "--single-node", "--default-bucket"])
        .env("GARAGE_DEFAULT_ACCESS_KEY", access_key())
        .env("GARAGE_DEFAULT_SECRET_KEY", secret_key())
        .env("GARAGE_DEFAULT_BUCKET", BUCKET)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output);
    let child = own_session(&mut command).spawn()?;
    Ok((child, api))
}

fn await_ready(child: &mut Child, endpoint: &str) -> Outcome<()> {
    let deadline = Instant::now() + Duration::from_secs(40);
    while signed_request(endpoint, &access_key(), &secret_key(), "HEAD", "", "").is_err() {
        if Instant::now() > deadline || !matches!(child.try_wait(), Ok(None)) {
            fail!("pre-staged Garage failed to become ready");
        }
        pause(0.1)?;
    }
    Ok(())
}

/// Real backend timings: the pinned pre-staged Garage behind a counting proxy, guest to host.
pub fn run_garage(
    binary: &Path,
    case: &Case,
    root: &Path,
    log: &Path,
    fixtures: &Path,
) -> Outcome<Value> {
    let executable = fixtures.join("garage");
    if digest(&executable)? != crate::bundle::GARAGE_SHA {
        fail!("Garage binary differs from pinned fixture");
    }
    let directory = root.join("garage");
    fs::create_dir(&directory)?;
    let mut garage_log = log.as_os_str().to_owned();
    garage_log.push(".garage");
    let (mut child, api) = spawn(&executable, &directory, Path::new(&garage_log))?;
    let mut proxy = match CountingProxy::start(api) {
        Ok(proxy) => proxy,
        Err(error) => {
            let _ = stop_group(&mut child, Duration::from_secs(10));
            return Err(error);
        }
    };
    let result = measure(binary, case, root, log, &mut child, &proxy, api);
    proxy.close();
    let stopped = stop_group(&mut child, Duration::from_secs(10));
    match (result, stopped) {
        (Err(mut error), Err(cleanup)) => {
            error.message += &format!("; Garage cleanup also failed: {}", cleanup.message);
            Err(error)
        }
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        (Ok(value), Ok(())) => Ok(value),
    }
}

fn measure(
    binary: &Path,
    case: &Case,
    root: &Path,
    log: &Path,
    child: &mut Child,
    proxy: &CountingProxy,
    api: u16,
) -> Outcome<Value> {
    await_ready(child, &format!("http://127.0.0.1:{api}"))?;
    let roots = Roots::create(root, 1)?;
    tree(&roots.guests[0], case.count, case.size, false, false, false)?;
    let expected = snapshot(&roots.guests[0], &Options::default())?;
    let endpoint = proxy.endpoint();
    let (access, secret) = (access_key(), secret_key());
    let mut config = case.config(root);
    config["direction"] = json!("vm-to-host");
    config["object_source"] =
        json!({"endpoint": endpoint, "bucket": BUCKET, "access_key": access, "secret_key": secret});
    let pid = child.id() as i32;
    Session::open(binary, &config, log, false, None)?.scoped(|session| {
        proxy.clear();
        let sampler = Sampler::start(vec![Root { pid, role: "garage".into(), start: None }], None, None);
        let (mut samples, mut phase) = (Vec::new(), Phase::default());
        let synced = phase.sync(session, &mut samples, 0, json!({}));
        let backend = sampler.finish();
        synced?;
        let backend = backend?;
        let request_counts = proxy.counts();
        let check = || verify_garage(&endpoint, &access, &secret, root, &expected);
        phase.check(check)?;
        let convergence = phase.finish(&samples);
        let reopened = validate_reopened(session, &mut samples, &[0], check)?;
        Ok(json!({"timing_schema": "convergence-v1", "initial_sync_wall_ns": samples[0]["wall_ns"], "samples": samples,
            "initial_convergence": convergence, "post_reopen_validation": reopened, "first_correct_visibility_ns": null,
            "backend_processes": backend, "backend": "Garage 2.3.0 through loopback counting proxy", "request_counts": request_counts,
            "counter_scope": "first completed synchronization; excludes setup and oracle requests", "proxy_thread_cpu_ns": null}))
    })
}
