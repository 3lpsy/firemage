use super::fixture::GuestHost;
use super::suite::{control_token, marker, record, wait_for};
use crate::corpus::write_file;
use crate::error::{Failure, Outcome};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Starts every guest concurrently while polling the VM list, as the API sees concurrent boots.
pub fn start_all(host: &GuestHost<'_>, vms: &[String]) -> Outcome<()> {
    let states = host.start_all(vms)?;
    if states.iter().any(|state| state["state"] != "running") {
        return Err(Failure::failed("real benchmark guest did not start"));
    }
    Ok(())
}

fn pending_bulk(host: &GuestHost<'_>, source_id: &str, vms: &[String]) -> Outcome<Option<Value>> {
    let status = host.get(&format!("/v1/mounts/{source_id}/status"))?;
    let activity = &status["activity"];
    let attached = status["active_attachment"]
        .as_str()
        .is_some_and(|active| vms.iter().any(|vm| vm == active));
    let installing = matches!(activity["phase"].as_str(), Some("staging" | "applying"));
    let staged = activity["metrics"]["staging_bytes_total"]
        .as_u64()
        .unwrap_or(0)
        >= 64 << 20;
    let unfinished = activity["operations_completed"].as_u64().unwrap_or(0)
        < activity["operations_total"].as_u64().unwrap_or(0);
    Ok((attached && installing && staged && unfinished).then_some(status))
}

/// A tiny control round trip while a 64 MiB input is still installing, then outbound authority.
pub fn sharing_and_authority(
    host: &GuestHost<'_>,
    output: &mut Value,
    source_id: &str,
    source: &Path,
    commands: &Path,
    vms: &[String],
    outputs: &[PathBuf],
) -> Outcome<()> {
    write_file(&source.join("bulk-added"), 64 << 20, 300_000, false)?;
    host.own(source)?;
    let pending = wait_for(30, || pending_bulk(host, source_id, vms))?;
    let observed = Instant::now();
    let started = Instant::now();
    fs::write(commands.join("ping"), "tiny-during-bulk")?;
    host.own(commands)?;
    wait_for(120, || {
        Ok(outputs
            .iter()
            .all(|directory| {
                fs::read_to_string(directory.join("ping"))
                    .is_ok_and(|text| text == "tiny-during-bulk")
            })
            .then_some(()))
    })?;
    let tiny_ns = started.elapsed().as_nanos() as u64;
    let overlap = host.get(&format!("/v1/mounts/{source_id}/status"))?;
    control_token(host, source, commands, "sharing")?;
    marker(host, vms, "sharing", None)?;
    record(
        output,
        json!({"name": "guest-sharing", "attachments": 2, "wall_ns": started.elapsed().as_nanos() as u64,
        "tiny_roundtrip_ns": tiny_ns, "bulk_status_at_tiny_completion": overlap, "bulk_status_before_tiny": pending,
        "pending_observation_to_tiny_start_ns": (started - observed).as_nanos() as u64,
        "tiny_scope": "independent control inbound and output outbound mounts; shared input bulk observed pending immediately before ping; continuous overlap is not established"}),
    )?;
    for directory in outputs {
        fs::write(directory.join("current"), "forbidden-host-edit")?;
    }
    wait_for(120, || {
        Ok(outputs
            .iter()
            .all(|directory| {
                fs::read_to_string(directory.join("current")).is_ok_and(|text| text == "sharing")
            })
            .then_some(()))
    })?;
    for vm in vms {
        if host.console(vm)?.contains("BENCH_HOST_WRITE_REACHED_GUEST") {
            return Err(Failure::failed("guest-to-host mount imported a host edit"));
        }
    }
    record(
        output,
        json!({"name": "guest-outbound-authority", "status": "passed"}),
    )?;
    Ok(())
}

/// Restarts the first guest, which must verify again and prove its read-only mount after a fresh boot.
pub fn restart(host: &GuestHost<'_>, output: &mut Value, vms: &[String]) -> Outcome<()> {
    let first = &vms[..1];
    let count =
        |text: &str, line: &str| text.lines().filter(|candidate| *candidate == line).count();
    let before = [count(&host.console(&first[0])?, "BENCH_VERIFIED_sharing")];
    host.action(&first[0], "stop")?;
    let started = Instant::now();
    host.action(&first[0], "start")?;
    marker(host, first, "sharing", Some(&before))?;
    record(
        output,
        json!({"name": "guest-restart", "wall_ns": started.elapsed().as_nanos() as u64}),
    )?;
    if count(&host.console(&first[0])?, "BENCH_READ_ONLY_OK") < 2 {
        return Err(Failure::failed(
            "read-only enforcement was not verified after a fresh guest boot",
        ));
    }
    record(
        output,
        json!({"name": "guest-read-only", "status": "passed"}),
    )?;
    Ok(())
}
