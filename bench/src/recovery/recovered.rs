use crate::control::{SESSION_UID, chown_tree};
use crate::corpus::write_file;
use crate::error::{Failure, Outcome};
use crate::oracle::{Options, Snapshot, verify_roots};
use crate::scenarios::{Roots, sync_converged, validate_reopened};
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// Swaps the exact path the scan hook names for new content, at the scan/read boundary.
pub(super) fn replace_at_boundary(event: &Value, roots: &Roots) -> Outcome<()> {
    let name = event["path_hex"]
        .as_str()
        .filter(|hex| !hex.is_empty() && event["path_truncated"] != true)
        .ok_or_else(|| Failure::failed("scan fault did not provide an exact relative path"))?;
    let name = hex::decode(name).map_err(|_| Failure::failed("scan fault path is not hex"))?;
    if name.starts_with(b"/") || name.split(|byte| *byte == b'/').any(|part| part == b"..") {
        return Err(Failure::failed("unsafe scan boundary path"));
    }
    let base = roots.source.as_os_str().as_bytes();
    let target = PathBuf::from(OsStr::from_bytes(&[base, b"/", &name].concat()));
    let replacement = roots.source.join("replacement");
    write_file(&replacement, 4096, 444, false)?;
    chown_tree(&replacement, SESSION_UID)?;
    fs::rename(&replacement, &target)?;
    Ok(())
}

pub(super) fn recovered_timings(
    session: &mut Session,
    expected: &Snapshot,
    roots: &Roots,
    options: &Options,
    mut samples: Vec<Value>,
) -> Outcome<Map<String, Value>> {
    let recovered = sync_converged(
        session,
        expected,
        roots,
        options,
        &mut samples,
        None,
        &[0],
        None,
    )?;
    let reopened = validate_reopened(session, &mut samples, &roots.attachments(), || {
        verify_roots(expected, &roots.all(), options)
    })?;
    let first = samples
        .iter()
        .find_map(|sample| sample.get("wall_ns").cloned())
        .unwrap_or(Value::Null);
    crate::jsonio::into_object(
        json!({"samples": samples, "initial_sync_wall_ns": first, "recovery_convergence": recovered["initial_convergence"],
        "post_reopen_validation": reopened}),
    )
}
