//! Case `lifecycle`: prepare, start, pause and resume a jailed Persistent guest, check the jailer
//! confined its VMM, then stop the daemon, pause the VMM behind its back and require the
//! restarted daemon to adopt that state.

use super::{firecracker::vmm_request, run::ensure};
use firemage_test_host::{guest, session::Session};
use serde_json::json;
use std::{path::PathBuf, time::Duration};

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    let definition = guest::merged(
        guest::definition(
            "lifecycle-recovery",
            "echo FIREMAGE_GUEST_READY\nsleep 300\n",
            &session.host.rootfs,
        ),
        json!({"kind": "persistent"}),
    );
    let vm = session.define(&definition)?;
    for (action, state) in [("prepare", "ready"), ("start", "running")] {
        let reply = session.action(&vm, action)?;
        ensure(reply["state"] == state, || format!("{action}: {reply}"))?;
    }
    session.wait_console(&vm, "FIREMAGE_GUEST_READY", Duration::from_secs(90))?;
    let running = live_sockets(session)?;
    ensure(running.len() == 1, || {
        format!("one running VMM expected: {running:?}")
    })?;
    super::jail::ensure_jailed(session, &vm, &running[0], 128)?;
    ensure(session.action(&vm, "pause")?["state"] == "paused", || {
        "pause".into()
    })?;
    let raw = session.post(
        &format!("/v1/vms/{vm}/firecracker"),
        &json!({"method": "GET", "path": "/"}),
    )?;
    ensure(
        raw["status"] == 200 && raw["body"]["state"] == "Paused",
        || format!("raw VMM status: {raw}"),
    )?;
    ensure(session.action(&vm, "resume")?["state"] == "running", || {
        "resume".into()
    })?;
    session.stop_server();
    let sockets = live_sockets(session)?;
    ensure(sockets.len() == 1, || {
        format!("one live VMM expected: {sockets:?}")
    })?;
    let (status, body) = vmm_request(
        &sockets[0],
        "PATCH",
        "/vm",
        Some(&json!({"state": "Paused"})),
    )?;
    ensure(status == 204, || {
        format!("out-of-band pause: {status} {body}")
    })?;
    session.start_server()?;
    session.wait_state(&vm, "paused", Duration::from_secs(30))?;
    ensure(session.action(&vm, "resume")?["state"] == "running", || {
        "resume after adoption".into()
    })?;
    ensure(session.action(&vm, "stop")?["state"] == "stopped", || {
        "stop".into()
    })?;
    session.wait_state(&vm, "stopped", Duration::from_secs(90))?;
    Ok(())
}

fn sockets(session: &Session<'_>) -> anyhow::Result<Vec<PathBuf>> {
    let directory = session.data.join("sockets");
    Ok(std::fs::read_dir(&directory)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "sock")
        })
        .collect())
}

// VMM sockets whose Firecracker answers `Running`.
fn live_sockets(session: &Session<'_>) -> anyhow::Result<Vec<PathBuf>> {
    Ok(sockets(session)?
        .into_iter()
        .filter(|socket| {
            vmm_request(socket, "GET", "/", None).is_ok_and(|(status, body)| {
                status == 200
                    && serde_json::from_str::<serde_json::Value>(&body)
                        .is_ok_and(|state| state["state"] == "Running")
            })
        })
        .collect())
}
