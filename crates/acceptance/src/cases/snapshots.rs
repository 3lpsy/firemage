//! Case `snapshots`: through the CLI, a paused jailed guest is saved, stopped and restored and
//! continues from its memory; its archive is downloaded, uploaded untrusted, refused until an
//! administrator trusts it, then restored into a never-booted VM of the same shape.

use super::run::ensure;
use firemage_test_host::{guest, process, session::Session, wait};
use serde_json::{Value, json};
use std::time::Duration;

// A token drawn at boot names this boot; restored memory keeps counting under it.
const SCRIPT: &str = r#"token=$(cat /proc/sys/kernel/random/uuid)
echo "SNAPSHOT_TOKEN:$token"
i=0
while :; do
    i=$((i + 1))
    echo "SNAPSHOT_TICK:$token:$i"
    sleep 1
done
"#;
const LONG: Duration = Duration::from_secs(120);

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    let definition = |name: &str| {
        guest::merged(
            guest::definition(name, SCRIPT, &session.host.rootfs),
            json!({"kind": "persistent"}),
        )
    };
    let vm = session.define(&definition("snapshot-source"))?;
    session.action(&vm, "start")?;
    let token = wait::until("the boot token", LONG, || Ok(token(&session.console(&vm)?)))?;
    session.wait_console(&vm, &format!("SNAPSHOT_TICK:{token}:3"), LONG)?;
    session.action(&vm, "pause")?;
    let before = highest_tick(&session.console(&vm)?, &token);
    let saved = save_and_restore(session, &vm, "checkpoint", || Ok(()))?;
    cli(session, &["vm", "resume", &vm])?;
    wait::condition("ticks from restored memory", LONG, || {
        Ok(highest_tick(&session.console(&vm)?, &token) > before)
    })?;
    ensure(is_one_boot(&session.console(&vm)?, &token), || {
        "the restored guest rebooted".into()
    })?;
    let archive = session.directory.join("checkpoint.fmsnap");
    cli(
        session,
        &[
            "snapshot",
            "download",
            "checkpoint",
            &archive.display().to_string(),
        ],
    )?;
    let size = std::fs::metadata(&archive)?.len();
    ensure(saved["size_bytes"] == size, || {
        format!("archive of {size} bytes for {saved}")
    })?;
    let uploaded = session.cli_json(&[
        "snapshot",
        "upload",
        &archive.display().to_string(),
        "--alias",
        "imported",
    ])?;
    ensure(
        uploaded["trusted"] == false && uploaded["source_vm_id"].is_null(),
        || format!("an upload must start untrusted and unbound: {uploaded}"),
    )?;
    let copy = session.define(&definition("snapshot-copy"))?;
    let refused = session.cli(&["vm", "snapshot", "restore", &copy, "imported"])?;
    ensure(
        !refused.status.success()
            && String::from_utf8_lossy(&refused.stderr).contains("must be trusted"),
        || format!("untrusted restore: {}", process::tail(&refused.stderr)),
    )?;
    cli(session, &["snapshot", "trust", "imported"])?;
    let restored = session.cli_json(&["vm", "snapshot", "restore", &copy, "imported"])?;
    ensure(restored["state"] == "paused", || {
        format!("restore into the copy: {restored}")
    })?;
    cli(session, &["vm", "resume", &copy])?;
    session.wait_console(&copy, &format!("SNAPSHOT_TICK:{token}:"), LONG)?;
    for id in [&vm, &copy] {
        cli(session, &["vm", "stop", id])?;
    }
    for alias in ["checkpoint", "imported"] {
        cli(session, &["snapshot", "delete", alias])?;
    }
    let library = session.cli_json(&["snapshot", "list"])?.to_string();
    ensure(
        !library.contains("checkpoint") && !library.contains("imported"),
        || format!("deleted snapshots remain: {library}"),
    )
}

/// Saves the paused `vm` as `alias`, stops it, runs `between`, and restores it paused.
pub fn save_and_restore(
    session: &Session<'_>,
    vm: &str,
    alias: &str,
    between: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<Value> {
    let saved = session.cli_json(&["vm", "snapshot", "save", vm, alias])?;
    ensure(
        saved["trusted"] == true && saved["source_vm_id"] == vm,
        || format!("a host snapshot is trusted and names its VM: {saved}"),
    )?;
    cli(session, &["vm", "stop", vm])?;
    session.wait_state(vm, "stopped", LONG)?;
    between()?;
    let restored = session.cli_json(&["vm", "snapshot", "restore", vm, alias])?;
    ensure(restored["state"] == "paused", || {
        format!("restore returns paused: {restored}")
    })?;
    Ok(saved)
}

fn cli(session: &Session<'_>, arguments: &[&str]) -> anyhow::Result<()> {
    let output = session.cli(arguments)?;
    process::ensure_success(&format!("firemage {}", arguments.join(" ")), &output)
}

fn token(console: &str) -> Option<String> {
    console
        .lines()
        .find_map(|line| line.trim().strip_prefix("SNAPSHOT_TOKEN:"))
        .map(str::to_owned)
}

// A reboot would print a fresh token; a truncated log may print none.
fn is_one_boot(console: &str, token: &str) -> bool {
    console
        .lines()
        .filter_map(|line| line.trim().strip_prefix("SNAPSHOT_TOKEN:"))
        .all(|seen| seen == token)
}

pub fn highest_tick(console: &str, token: &str) -> u64 {
    let prefix = format!("SNAPSHOT_TICK:{token}:");
    console
        .lines()
        .filter_map(|line| line.trim().strip_prefix(&prefix)?.parse().ok())
        .max()
        .unwrap_or(0)
}
