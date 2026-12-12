use super::convergence::{converge, sync_converged, validate_reopened};
use super::engine::Run;
use super::families::{idle, interactive};
use super::phase::{Phase, Roots};
use super::protect::{protection, skipped};
use crate::corpus::write_file;
use crate::error::{Failure, Outcome};
use crate::matrix::Case;
use crate::oracle::{Options, Sentinel, Snapshot, snapshot, storage_bytes, verify_roots};
use crate::session::Session;
use base64::Engine;
use serde_json::{Map, Value, json};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The first expected file seen from the destination, used for first-visibility latency.
fn sentinel(expected: &Snapshot, target: &Path) -> Option<Sentinel> {
    let (name, entry) = expected.iter().find(|(_, entry)| entry["kind"] == "file")?;
    let relative = base64::engine::general_purpose::STANDARD
        .decode(name)
        .ok()?;
    let mut bytes = target.as_os_str().as_bytes().to_vec();
    bytes.push(b'/');
    bytes.extend_from_slice(&relative);
    let path = PathBuf::from(OsStr::from_bytes(&bytes));
    Some(Sentinel {
        path,
        sha256: entry["sha256"].as_str()?.to_owned(),
        size: entry["size"].as_u64()?,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn workload(
    session: &mut Session,
    case: &Case,
    mut expected: Snapshot,
    roots: &Roots,
    active: &Path,
    options: &Options,
    samples: &mut Vec<Value>,
    result: &mut Map<String, Value>,
    run: Run,
    root: &Path,
) -> Outcome<()> {
    let target = if case.direction == "vm-to-host" {
        roots.source.as_path()
    } else {
        roots.guests[0].as_path()
    };
    // The initial timing joins the result early so a later convergence failure still reports it.
    let converged = {
        let mut early = |initial: &Map<String, Value>| result.extend(initial.clone());
        sync_converged(
            session,
            &expected,
            roots,
            options,
            samples,
            sentinel(&expected, target),
            &[0],
            Some(&mut early),
        )?
    };
    result.extend(converged);
    if run.first_sync {
        if run.batch_timing {
            result.insert("oracle_status".into(), json!("passed"));
        }
        return Ok(());
    }
    if case.variant == "protection" {
        result.extend(protection(
            session,
            roots,
            active,
            &expected,
            options,
            &root.join("outside"),
            samples,
        )?);
        return Ok(());
    }
    match case.family {
        "idle" => result.extend(idle(session, case, roots, &expected, options, samples)?),
        "interactive" => {
            result.extend(interactive(session, case, roots, options, samples)?);
            expected = snapshot(active, options)?;
        }
        "conflict" => {
            write_file(&roots.source.join("d0000/f000000"), 4096, 777, false)?;
            write_file(&roots.guests[0].join("d0000/f000000"), 4096, 888, false)?;
            let winner = if case.policy == "host-wins" {
                &roots.source
            } else {
                &roots.guests[0]
            };
            expected = snapshot(winner, options)?;
            let conflict = sync_converged(
                session,
                &expected,
                roots,
                options,
                samples,
                None,
                &[0],
                None,
            )?;
            result.insert(
                "conflict_convergence".into(),
                conflict["initial_convergence"].clone(),
            );
        }
        _ => {}
    }
    if case.family != "conflict" {
        let mut phase = Phase::default();
        result.insert(
            "final_convergence".into(),
            converge(session, &expected, roots, options, &mut phase, samples)?,
        );
    }
    let reopened = validate_reopened(session, samples, &roots.attachments(), || {
        verify_roots(&expected, &roots.all(), options)
    })?;
    result.insert("post_reopen_validation".into(), reopened);
    result.insert(
        "final_status".into(),
        session.request("status", json!({}), false, 600.0)?["result"].clone(),
    );
    result.insert(
        "destination_storage".into(),
        json!(
            roots
                .guests
                .iter()
                .map(|guest| storage_bytes(guest))
                .collect::<Vec<_>>()
        ),
    );
    if case.family == "special" && case.variant == "sparse" {
        for path in roots.all() {
            let info = fs::metadata(path.join("sparse"))?;
            if info.blocks() * 512 >= info.len() / 2 {
                return Err(Failure::failed("sparse destination lost its holes"));
            }
        }
    }
    if matches!(case.variant, "sockets" | "oversized") {
        result.insert(
            "skipped_oracle".into(),
            skipped(session, case, active, roots)?,
        );
    }
    Ok(())
}
