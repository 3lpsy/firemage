//! Read-only host-to-VM mount enforcement and remote CLI directory mounts over WebSocket.
#![allow(unsafe_code)]

use super::local::{LONG, publish};
use crate::cases::run::ensure;
use firemage_test_host::{guest, process, session::Session, wait};
use serde_json::json;
use std::{
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::Path,
    process::{Child, Stdio},
    time::Duration,
};

const SCRIPT: &str = r#"set -eu
[ "$(cat /readonly/ro.txt)" = readonly-before ]
if (printf 'tamper\n' > /readonly/ro.txt) 2>/dev/null; then
    echo RO_WRITE_ALLOWED
    exit 1
fi
if (printf 'extra\n' > /readonly/forbidden) 2>/dev/null; then
    echo RO_CREATE_ALLOWED
    exit 1
fi
[ "$(cat /remote/from-host)" = remote-before ]
printf 'remote-from-guest\n' > /remote/from-guest
echo REMOTE_RO_READY
while :; do
    printf 'RO_SEEN:%s\n' "$(cat /readonly/ro.txt)"
    printf 'REMOTE_SEEN:%s\n' "$(cat /remote/from-host)"
    sleep 1
done
"#;

pub(super) fn run(session: &Session<'_>) -> anyhow::Result<()> {
    let owner = session.slot.ids.base;
    let ro_source = session.mount_root.join("readonly");
    create_owned_dir(&ro_source, owner)?;
    publish(
        &session.mount_root,
        &ro_source,
        "ro.txt",
        "readonly-before\n",
        owner,
    )?;
    let ro_mount = create_mount(
        session,
        &json!({
            "name": "readonly-acceptance",
            "source": {"kind": "local", "path": ro_source},
            "conflict_policy": "host-wins",
            "limits": {"max_entries": 1000, "max_file_bytes": 1048576, "max_total_bytes": 8388608},
        }),
    )?;
    // Remote CLI directories live outside the server's local mount roots.
    let remote_source = session.directory.join("remote-source");
    let remote_state = session.directory.join("remote-state");
    create_owned_dir(&remote_source, owner)?;
    publish(
        &session.directory,
        &remote_source,
        "from-host",
        "remote-before\n",
        owner,
    )?;
    let remote_mount = create_mount(
        session,
        &json!({
            "name": "remote-acceptance",
            "source": {"kind": "remote", "endpoint_id": "acceptance-cli"},
            "conflict_policy": "host-wins",
            "limits": {"max_entries": 1000, "max_file_bytes": 1048576, "max_total_bytes": 8388608},
        }),
    )?;
    let log = session.directory.join("mount-connect.log");
    let mut connector = RemoteConnector::spawn(
        session,
        &remote_mount,
        &remote_source,
        &remote_state,
        owner,
        &log,
    )?;
    wait::condition("remote CLI mount connected", LONG, || {
        if let Some(status) = connector.try_wait()? {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            anyhow::bail!("mount connect exited ({status}): {text}");
        }
        Ok(std::fs::read_to_string(&log)
            .unwrap_or_default()
            .contains("Mount connected"))
    })?;
    let vm = session.define(&guest::merged(
        guest::definition("mounted-remote-ro", SCRIPT, &session.host.rootfs),
        json!({
            "kind": "persistent",
            "mount_init": "managed-v1",
            "mounts": [
                {
                    "mount_id": ro_mount,
                    "guest_path": "/readonly",
                    "direction": "host-to-vm",
                    "read_only": true,
                    "startup": "blocking",
                },
                {
                    "mount_id": remote_mount,
                    "guest_path": "/remote",
                    "direction": "bidirectional",
                    "startup": "blocking",
                },
            ],
        }),
    ))?;
    ensure(session.action(&vm, "start")?["state"] == "running", || {
        "remote/read-only VM start".into()
    })?;
    session.wait_console(&vm, "REMOTE_RO_READY", LONG)?;
    ensure(
        std::fs::read(ro_source.join("ro.txt"))? == b"readonly-before\n"
            && !ro_source.join("forbidden").exists(),
        || "guest write modified the read-only host source".into(),
    )?;
    let guest_reply = remote_source.join("from-guest");
    wait::condition("remote CLI guest write on host", LONG, || {
        Ok(std::fs::read(&guest_reply).is_ok_and(|bytes| bytes == b"remote-from-guest\n"))
    })?;
    publish(
        &session.mount_root,
        &ro_source,
        "ro.txt",
        "readonly-after\n",
        owner,
    )?;
    publish(
        &session.directory,
        &remote_source,
        "from-host",
        "remote-after\n",
        owner,
    )?;
    wait::condition(
        "host updates synced into read-only and remote mounts",
        LONG,
        || {
            let console = session.console(&vm)?;
            Ok(console.contains("RO_SEEN:readonly-after")
                && console.contains("REMOTE_SEEN:remote-after"))
        },
    )?;
    session.action(&vm, "stop")?;
    session.wait_state(&vm, "stopped", LONG)?;
    drop(connector);
    for id in [&ro_mount, &remote_mount] {
        wait::condition(&format!("mount worker {id} exit"), LONG, || {
            Ok(session.get(&format!("/v1/mounts/{id}/status"))?.is_null())
        })?;
    }
    Ok(())
}

fn create_owned_dir(path: &Path, owner: u32) -> anyhow::Result<()> {
    std::fs::create_dir(path)?;
    std::os::unix::fs::chown(path, Some(owner), Some(owner))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn create_mount(session: &Session<'_>, spec: &serde_json::Value) -> anyhow::Result<String> {
    let created = session.post("/v1/mounts", spec)?;
    created["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("mount without id: {created}"))
}

// Holds a background `firemage mount connect` process and interrupts it cleanly on drop.
struct RemoteConnector(Option<Child>);

impl RemoteConnector {
    fn spawn(
        session: &Session<'_>,
        id: &str,
        source: &Path,
        state: &Path,
        owner: u32,
        log_path: &Path,
    ) -> anyhow::Result<Self> {
        let log = std::fs::File::create(log_path)?;
        let owner_str = owner.to_string();
        let mut command = session.cli_command(&[
            "mount",
            "connect",
            id,
            &source.display().to_string(),
            "--uid",
            &owner_str,
            "--gid",
            &owner_str,
            "--state",
            &state.display().to_string(),
        ])?;
        command
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        // SAFETY: prctl only marks the child so it exits if the test harness dies.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        Ok(Self(Some(command.spawn()?)))
    }

    fn try_wait(&mut self) -> anyhow::Result<Option<std::process::ExitStatus>> {
        match &mut self.0 {
            Some(child) => Ok(child.try_wait()?),
            None => Ok(None),
        }
    }
}

impl Drop for RemoteConnector {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            // SAFETY: signals a child process this guard spawned and has not reaped.
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
            let _ = process::wait_through_stop(&mut child, Duration::from_secs(15));
        }
    }
}
