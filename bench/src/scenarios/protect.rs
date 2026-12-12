use super::phase::{Phase, Roots};
use crate::corpus::{block, write_file};
use crate::error::{Failure, Outcome};
use crate::jsonio::{digest, digest_bytes};
use crate::matrix::Case;
use crate::oracle::{Options, Snapshot, encode, snapshot, verify};
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt, symlink};
use std::path::Path;
use std::time::Instant;

/// One unmeasured sync whose skip diagnostics must be bounded and whose skipped paths never copy.
pub fn skipped(session: &mut Session, case: &Case, active: &Path, roots: &Roots) -> Outcome<Value> {
    let outcome = session.request(
        "sync",
        json!({"attachment": 0, "timeout_ms": 600_000}),
        false,
        600.0,
    )?;
    let diagnostics = outcome["result"]
        .get("result")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let unbounded = diagnostics["issues"].as_object().is_some_and(|issues| {
        issues
            .values()
            .any(|values| values.as_array().is_some_and(|list| list.len() > 64))
    });
    if diagnostics["skipped_count"].as_u64().unwrap_or(0) < 160 || unbounded {
        return Err(Failure::failed(format!(
            "missing or unbounded skipped diagnostics: {diagnostics}"
        )));
    }
    let limit = case.max_file_bytes() + 1;
    let oversized = case.variant == "oversized";
    let destinations: Vec<&Path> = if active != roots.source {
        vec![&roots.source]
    } else {
        roots.guests.iter().map(|path| path.as_path()).collect()
    };
    for index in 0..160 {
        let name = format!(
            "{}-{index:03}",
            if oversized { "oversized" } else { "socket" }
        );
        let info = fs::symlink_metadata(active.join(&name))?;
        if oversized && info.len() != limit {
            return Err(Failure::failed("skipped oversized source changed"));
        }
        if !oversized && !info.file_type().is_socket() {
            return Err(Failure::failed("skipped source socket changed type"));
        }
        if destinations
            .iter()
            .any(|destination| fs::symlink_metadata(destination.join(&name)).is_ok())
        {
            return Err(Failure::failed("skipped path was copied to a destination"));
        }
    }
    Ok(diagnostics)
}

/// Replaces converged files with an oversized file, an escaping link and an external hardlink, twice.
pub fn protection(
    session: &mut Session,
    roots: &Roots,
    active: &Path,
    expected: &Snapshot,
    options: &Options,
    outside: &Path,
    samples: &mut Vec<Value>,
) -> Outcome<Map<String, Value>> {
    let outside_sha = digest_bytes(&block(999, 0)[..64]);
    if digest(outside)? != outside_sha {
        return Err(Failure::failed(
            "destination replacement wrote through an external hardlink",
        ));
    }
    let guest = roots.guests[0].as_path();
    let passive = if active == guest {
        roots.source.as_path()
    } else {
        guest
    };
    let maximum = options.max_file_bytes.unwrap_or_default();
    fs::remove_file(passive.join("external-hardlink"))?;
    fs::hard_link(outside, passive.join("external-hardlink"))?;
    fs::remove_file(active.join("retained-size"))?;
    fs::File::create(active.join("retained-size"))?.set_len(maximum + 1)?;
    fs::remove_file(active.join("retained-link"))?;
    symlink("../outside", active.join("retained-link"))?;
    write_file(&active.join("healthy-change"), 64, 403, false)?;
    let mut filtered = options.clone();
    filtered.ignored.push(b"retained-link".to_vec());
    let active_expected = snapshot(active, &filtered)?;
    let mut passive_expected = expected.clone();
    let hardlink = encode(b"external-hardlink");
    let mut entry = expected
        .get(&hardlink)
        .cloned()
        .ok_or_else(|| Failure::failed("protection corpus lacks its external hardlink"))?;
    let modified = fs::metadata(outside)?;
    entry["sha256"] = json!(outside_sha);
    entry["modified_ns"] = json!(modified.mtime() * 1_000_000_000 + modified.mtime_nsec());
    passive_expected.insert(hardlink, entry);
    let healthy = encode(b"healthy-change");
    passive_expected.insert(healthy.clone(), active_expected[&healthy].clone());
    let mut result = Map::new();
    for reopened in [false, true] {
        let mut reopen_ns = None;
        if reopened {
            let started = Instant::now();
            session.request("reopen", json!({}), false, 600.0)?;
            reopen_ns = Some(started.elapsed().as_nanos() as u64);
        }
        let mut phase = Phase::default();
        let sample = phase.sync(session, samples, 0, json!({}))?;
        phase.check(|| {
            verify(active, &active_expected, &filtered)?;
            verify(passive, &passive_expected, options)?;
            if digest(outside)? != outside_sha {
                return Err(Failure::failed(
                    "unsafe symlink escaped its filesystem endpoint",
                ));
            }
            if fs::metadata(active.join("retained-size"))?.len() != maximum + 1 {
                return Err(Failure::failed(
                    "skipped oversized source was removed or rewritten",
                ));
            }
            if sample["probe"]["result"]["skipped_count"]
                .as_u64()
                .unwrap_or(0)
                < 2
            {
                return Err(Failure::failed(
                    "oversized and unsafe-link protection did not report both skipped paths",
                ));
            }
            Ok(())
        })?;
        let mut timing = phase.finish(samples);
        let key = if reopened {
            "post_reopen_validation"
        } else {
            "protection_convergence"
        };
        if let (Some(object), Some(reopen)) = (timing.as_object_mut(), reopen_ns) {
            object.remove("total_wall_ns");
            object.insert("reopen_wall_ns".into(), json!(reopen));
        }
        result.insert(key.into(), timing);
    }
    result.insert("protection".into(), json!("retained destination after oversized/unsafe-link replacement; external hardlink and symlink confinement"));
    Ok(result)
}
