use super::garage::run_garage;
use super::store::ObjectStore;
use crate::corpus::tree;
use crate::error::Outcome;
use crate::fail;
use crate::matrix::{Case, MIB};
use crate::oracle::{Options, Snapshot, payload_bytes, snapshot, verify};
use crate::scenarios::{Phase, Roots, validate_reopened};
use crate::session::Session;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

/// Object-source workloads: the loopback fault fixture for each variant, or the real Garage backend.
pub fn run_objects(
    binary: &Path,
    case: &Case,
    root: &Path,
    log: &Path,
    fixtures: &Path,
) -> Outcome<Value> {
    if case.variant == "garage" {
        return run_garage(binary, case, root, log, fixtures);
    }
    let roots = Roots::create(root, 1)?;
    let upload = matches!(case.variant, "multipart" | "failed-completion" | "revoke");
    let active = if upload {
        &roots.guests[0]
    } else {
        &roots.source
    };
    let (count, size) = if upload {
        (1, 16 * MIB)
    } else {
        (case.count, case.size)
    };
    tree(active, count, size, false, false, false)?;
    let expected = snapshot(active, &Options::default())?;
    let mut store = ObjectStore::start(&root.join("object-store"))?;
    let result = (|| {
        if !upload {
            seed(&store, &roots.source, "")?;
        }
        let mut config = case.config(root);
        config["direction"] = json!(if upload { "vm-to-host" } else { "host-to-vm" });
        config["object_source"] = store.config();
        Session::open(binary, &config, log, false, None)?
            .scoped(|session| measure(session, case, &store, &roots, &expected))
    })();
    store.close();
    result
}

/// Puts every source file into the store under its relative path, as the host side starts populated.
fn seed(store: &ObjectStore, directory: &Path, prefix: &str) -> Outcome<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            seed(store, &entry.path(), &format!("{name}/"))?;
        } else if kind.is_file() {
            store.put_file(&name, &entry.path())?;
        }
    }
    Ok(())
}

fn before(counts: &Value, name: &str) -> u64 {
    counts.get(name).and_then(Value::as_u64).unwrap_or_default()
}

fn measure(
    session: &mut Session,
    case: &Case,
    store: &ObjectStore,
    roots: &Roots,
    expected: &Snapshot,
) -> Outcome<Value> {
    store.clear_counts();
    match case.variant {
        "metadata-latency" => store.set_latency(0.025),
        "failed-completion" => store.set_fail_completion(true),
        _ => {}
    }
    let (revoke, recovering) = (
        case.variant == "revoke",
        matches!(case.variant, "revoke" | "failed-completion"),
    );
    let mut extra = json!({"allow_error": recovering});
    if revoke {
        extra["revoke_after_ms"] = json!(5);
    }
    let (mut samples, mut warm) = (Vec::new(), Vec::new());
    let mut phase = Phase::default();
    phase.sync(session, &mut samples, 0, extra)?;
    let before_recovery = store.counts();
    if recovering {
        if samples
            .last()
            .is_some_and(|sample| sample["probe"]["ok"] == true)
        {
            fail!("injected S3 failure was not observed");
        }
        if case.variant == "failed-completion" && store.has_uploads() {
            fail!("failed S3 operation retained multipart uploads");
        }
        store.set_fail_completion(false);
        if revoke {
            session.request("disconnect_source", json!({}), false, 600.0)?;
            session.request("restore_source", json!({}), false, 600.0)?;
            if store.has_uploads() {
                fail!("reauthorized S3 recovery retained orphan multipart uploads");
            }
        }
        session.request("reopen", json!({}), false, 600.0)?;
        phase = Phase::default();
        phase.sync(session, &mut samples, 0, json!({}))?;
    }
    if case.variant == "warm" {
        for _ in 0..5 {
            warm.push(samples.len());
            phase.sync(session, &mut samples, 0, json!({}))?;
        }
    }
    let check = || -> Outcome<()> {
        verify(&roots.guests[0], expected, &Options::default())?;
        store.verify(expected)
    };
    phase.check(check)?;
    let convergence = phase.finish(&samples);
    if matches!(case.variant, "multipart" | "failed-completion")
        && !["MULTIPART_CREATE", "MULTIPART_PART", "MULTIPART_COMPLETE"]
            .iter()
            .all(|name| before(&before_recovery, name) > 0)
    {
        fail!("multipart workload did not reach its required request boundaries");
    }
    if case.variant == "failed-completion" && before(&before_recovery, "MULTIPART_ABORT") == 0 {
        fail!("failed multipart completion did not exercise abort cleanup");
    }
    let reopened = validate_reopened(session, &mut samples, &[0], check)?;
    let scope = revoke.then_some(
        "generic in-flight RequestAuthorizer revocation; multipart phase not guaranteed",
    );
    let mut result = json!({"timing_schema": "convergence-v1", "initial_sync_wall_ns": samples[0]["wall_ns"],
        "first_correct_visibility_ns": null, "post_reopen_validation": reopened, "warm_sample_indices": warm,
        "request_counts": store.counts(), "requests_before_recovery": before_recovery, "revocation_scope": scope,
        "multipart_revocation_observed": null, "fixture_latency_ms": store.latency_ms(),
        "backend": "loopback development fixture; filesystem buffered storage", "fixture_thread_cpu_ns": null,
        "payload_bytes": payload_bytes(expected)});
    result[if recovering {
        "recovery_convergence"
    } else {
        "initial_convergence"
    }] = convergence;
    result["samples"] = json!(samples);
    Ok(result)
}
