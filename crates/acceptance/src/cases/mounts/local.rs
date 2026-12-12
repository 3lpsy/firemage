//! Local synchronized mount: bidirectional edits, snapshot restore without rewinding the
//! host source, and idle worker teardown, followed by read-only and remote CLI mount checks.

use crate::cases::{run::ensure, snapshots::save_and_restore};
use firemage_test_host::{guest, session::Session, wait};
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, path::Path, time::Duration};

const SCRIPT: &str = r#"set -eu
[ "$(cat /workspace/source)" = before ]
printf 'guest-created\n' > /workspace/guest.created
printf 'MOUNT_READY\n'
while :; do
    printf 'MOUNT_OBSERVED:%s\n' "$(cat /workspace/source)"
    if [ -f /workspace/request ] && ! cmp -s /workspace/request /workspace/reply; then
        cp /workspace/request /workspace/reply
    fi
    sleep 1
done
"#;
pub(super) const LONG: Duration = Duration::from_secs(120);

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    local_snapshot_roundtrip(session)?;
    super::remote_ro::run(session)
}

fn local_snapshot_roundtrip(session: &Session<'_>) -> anyhow::Result<()> {
    let owner = session.slot.ids.base;
    let source = session.mount_root.join("shared");
    std::fs::create_dir(&source)?;
    std::os::unix::fs::chown(&source, Some(owner), Some(owner))?;
    publish(&session.mount_root, &source, "source", "before\n", owner)?;
    let mount = session.post(
        "/v1/mounts",
        &json!({
            "name": "shared-acceptance", "source": {"kind": "local", "path": source},
            "conflict_policy": "host-wins",
            "limits": {"max_entries": 1000, "max_file_bytes": 1048576, "max_total_bytes": 8388608},
        }),
    )?;
    let mount = mount["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("mount without id: {mount}"))?;
    let vm = session.define(&guest::merged(
        guest::definition("mounted", SCRIPT, &session.host.rootfs),
        json!({
            "kind": "persistent", "mount_init": "managed-v1",
            "userdata": "test \"$(cat /workspace/source)\" = before\n",
            "mounts": [{"mount_id": mount, "guest_path": "/workspace", "startup": "blocking"}],
        }),
    ))?;
    ensure(session.action(&vm, "start")?["state"] == "running", || {
        "mounted start".into()
    })?;
    session.wait_console(&vm, "MOUNT_READY", LONG)?;
    let created = source.join("guest.created");
    wait::condition("the guest's write on the host", LONG, || {
        Ok(created.exists())
    })?;
    ensure(std::fs::read(&created)? == b"guest-created\n", || {
        "guest write content".into()
    })?;
    let status = session.get(&format!("/v1/mounts/{mount}/status"))?;
    ensure(
        status["attachments"] == 1 && status["source_connected"] == true,
        || format!("mount status {status}"),
    )?;
    publish(
        &session.mount_root,
        &source,
        "request",
        "roundtrip-one",
        owner,
    )?;
    let reply = source.join("reply");
    wait::condition("the guest's reply on the host", LONG, || {
        Ok(std::fs::read(&reply).is_ok_and(|bytes| bytes == b"roundtrip-one"))
    })?;
    // The source changes only while the VM is stopped, so `after` on its console proves the
    // restored workload read the current source rather than the snapshot's.
    session.action(&vm, "pause")?;
    save_and_restore(session, &vm, "mounted-checkpoint", || {
        publish(&session.mount_root, &source, "source", "after\n", owner)
    })?;
    session.action(&vm, "resume")?;
    wait::condition(
        "the restored workload reading the current source",
        LONG,
        || Ok(session.console(&vm)?.contains("MOUNT_OBSERVED:after")),
    )?;
    ensure(std::fs::read(source.join("source"))? == b"after\n", || {
        "the snapshot rewound the shared mount".into()
    })?;
    session.action(&vm, "stop")?;
    session.wait_state(&vm, "stopped", LONG)?;
    wait::condition("the idle mount worker's exit", LONG, || {
        Ok(session
            .get(&format!("/v1/mounts/{mount}/status"))?
            .is_null())
    })
}

// Writes beside the source and renames in, so the worker sees one complete owned file.
pub(super) fn publish(
    staging: &Path,
    source: &Path,
    name: &str,
    content: &str,
    owner: u32,
) -> anyhow::Result<()> {
    let staged = staging.join(format!("staged-{name}"));
    std::fs::write(&staged, content)?;
    std::os::unix::fs::chown(&staged, Some(owner), Some(owner))?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&staged, source.join(name))?;
    Ok(())
}
