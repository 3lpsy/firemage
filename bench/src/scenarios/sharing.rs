use super::convergence::{converge, sync_converged, validate_reopened};
use super::phase::{Phase, Roots};
use crate::control::{owned_root, remove_owned};
use crate::corpus::{tree, write_file};
use crate::error::{Failure, Outcome};
use crate::jsonio::digest;
use crate::matrix::Case;
use crate::metrics::Sampler;
use crate::oracle::{Options, Snapshot, encode, snapshot, verify, verify_roots};
use crate::session::{Measure, Session, roots_of};
use serde_json::{Map, Value, json};
use std::path::Path;
use std::time::Instant;

/// Shared and fair worker scheduling: a bulk transfer beside a tiny edit, or an independent peer mount.
#[allow(clippy::too_many_arguments)]
pub fn sharing(
    session: &mut Session,
    case: &Case,
    expected: &Snapshot,
    roots: &Roots,
    options: &Options,
    binary: &Path,
    root: &Path,
    log: &Path,
) -> Outcome<Map<String, Value>> {
    session.require(&["async"])?;
    let mut samples = Vec::new();
    let mut result = sync_converged(
        session,
        expected,
        roots,
        options,
        &mut samples,
        None,
        &roots.attachments(),
        None,
    )?;
    let mut expected = expected.clone();
    if case.variant == "independent" {
        let other_root = owned_root(root, "independent")?;
        let measured = independent(
            session,
            case,
            roots,
            options,
            binary,
            &other_root,
            log,
            &mut expected,
            &mut samples,
        );
        let removed = remove_owned(&other_root, root);
        measured?;
        removed?;
    } else {
        let last = roots.guests.len() - 1;
        write_file(&roots.guests[0].join("bulk-added"), 128 << 20, 901, false)?;
        write_file(&roots.guests[last].join("tiny-added"), 64, 902, false)?;
        for (name, guest) in [(&b"bulk-added"[..], 0), (&b"tiny-added"[..], last)] {
            let key = encode(name);
            let entry = snapshot(&roots.guests[guest], options)?
                .remove(&key)
                .ok_or_else(|| Failure::failed("generated addition is missing"))?;
            expected.insert(key, entry);
        }
        let sampler = Sampler::start(roots_of(&session.pids()?), Some(root.join("state")), None);
        let started = Instant::now();
        let timed = (|| -> Outcome<u64> {
            let bulk = session.start(0, 300_000, None)?;
            let tiny = session.start(last as u64, 300_000, None)?;
            session.wait(&tiny, 600.0)?;
            let tiny_ns = started.elapsed().as_nanos() as u64;
            session.wait(&bulk, 600.0)?;
            Ok(tiny_ns)
        })();
        let processes = sampler.finish()?;
        samples.push(json!({"tiny_operation_ns": timed?, "processes": processes, "queue_ns": null, "yield_ns": null}));
        // Both generated additions must survive before the final all-attachment reconciliation.
        if digest(&roots.source.join("bulk-added"))? != digest(&roots.guests[0].join("bulk-added"))?
            || digest(&roots.source.join("tiny-added"))?
                != digest(&roots.guests[last].join("tiny-added"))?
        {
            return Err(Failure::failed("concurrent worker additions were lost"));
        }
    }
    let mut phase = Phase::default();
    result.insert(
        "final_convergence".into(),
        converge(session, &expected, roots, options, &mut phase, &mut samples)?,
    );
    let reopened = validate_reopened(session, &mut samples, &roots.attachments(), || {
        verify_roots(&expected, &roots.all(), options)
    })?;
    result.insert("post_reopen_validation".into(), reopened);
    result.insert(
        "final_status".into(),
        session.request("status", json!({}), false, 600.0)?["result"].clone(),
    );
    result.insert("samples".into(), json!(samples));
    Ok(result)
}

/// A separate peer mount's tiny sync measured while this session's bulk transfer is in flight.
#[allow(clippy::too_many_arguments)]
fn independent(
    session: &mut Session,
    case: &Case,
    roots: &Roots,
    options: &Options,
    binary: &Path,
    other_root: &Path,
    log: &Path,
    expected: &mut Snapshot,
    samples: &mut Vec<Value>,
) -> Outcome<()> {
    let other = Roots::create(other_root, 1)?;
    tree(&other.source, 1, 4096, false, false, false)?;
    let other_expected = snapshot(&other.source, &Options::default())?;
    let mut peer_log = log.as_os_str().to_owned();
    peer_log.push(".peer");
    let peer = Session::open(
        binary,
        &case.config(other_root),
        Path::new(&peer_log),
        false,
        None,
    )?;
    peer.scoped(|peer| {
        write_file(&roots.source.join("bulk-added"), 128 << 20, 901, false)?;
        *expected = snapshot(&roots.source, options)?;
        let bulk = session.start(0, 300_000, None)?;
        let mut tiny = peer.measured(Measure::default())?;
        tiny["tiny_operation_ns"] = tiny["wall_ns"].clone();
        session.wait(&bulk, 600.0)?;
        verify(&other.guests[0], &other_expected, &Options::default())?;
        samples.push(tiny);
        Ok(())
    })
}
