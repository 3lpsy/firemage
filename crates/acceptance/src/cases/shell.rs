//! Case `shell`: interactive `firemage vm shell` over vsock PTY on a persistent guest — command
//! execution, live `TIOCSWINSZ` resize reflected by `stty size`, detach and reattach with state
//! and scrollback preserved, and clean exit.

use super::run::ensure;
use firemage_test_host::{
    guest,
    session::{PtyChild, Session},
    wait,
};
use serde_json::{Value, json};
use std::time::Duration;

const LONG: Duration = Duration::from_secs(120);
const PTY_WAIT: Duration = Duration::from_secs(30);
const SESSION_NAME: &str = "work";

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    let definition = guest::merged(
        guest::definition(
            "shell-guest",
            "echo SHELL_VM_READY\nsleep 600\n",
            &session.host.rootfs,
        ),
        json!({
            "kind": "persistent",
            "guest_agent": true,
            "web_terminal": {
                "command": ["/bin/sh", "-i"],
                "sessions": {
                    "work": {}
                }
            }
        }),
    );
    let vm = session.define(&definition)?;
    ensure(session.action(&vm, "start")?["state"] == "running", || {
        "shell VM start".into()
    })?;
    session.wait_console(&vm, "SHELL_VM_READY", LONG)?;
    wait::condition("guest shell service readiness", LONG, || {
        let Ok(sessions) = session.cli_json(&["vm", "session", "list", &vm]) else {
            return Ok(false);
        };
        Ok(session_row(&sessions, SESSION_NAME)
            .is_some_and(|row| row["state"] == "not-started" && row["configured"] == true))
    })?;
    first_attach_resize_and_detach(session, &vm)?;
    wait::condition("detached session listed as running", PTY_WAIT, || {
        let sessions = session.cli_json(&["vm", "session", "list", &vm])?;
        Ok(session_row(&sessions, SESSION_NAME).is_some_and(|row| {
            row["state"] == "running"
                && row["attached"] == false
                && row["rows"] == 40
                && row["cols"] == 120
        }))
    })?;
    reattach_and_exit(session, &vm)?;
    session.action(&vm, "stop")?;
    session.wait_state(&vm, "stopped", LONG)?;
    Ok(())
}

fn first_attach_resize_and_detach(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    let mut command = session.cli_command(&["vm", "shell", vm, SESSION_NAME])?;
    let mut pty = PtyChild::spawn(&mut command, 24, 80)?;
    pty.wait_for("[Ctrl+C detaches", PTY_WAIT)?;
    pty.wait_for("# ", PTY_WAIT)?;
    // `printf` keeps the marker out of the echoed input line so only guest output matches.
    pty.write_all(
        b"SESSION_TAG=kept-across-detach; printf 'SHELL_%s:%s\\n' INIT \"$(stty size)\"\n",
    )?;
    pty.wait_for("SHELL_INIT:24 80", PTY_WAIT)?;
    pty.resize(40, 120)?;
    pty.write_all(
        b"i=0; while [ \"$i\" -lt 20 ]; do s=$(stty size); if [ \"$s\" = \"40 120\" ]; then printf 'SHELL_%s:%s\\n' RESIZED \"$s\"; break; fi; i=$((i+1)); sleep 1; done\n",
    )?;
    pty.wait_for("SHELL_RESIZED:40 120", PTY_WAIT)?;
    // Default named-session detach sequence: ctrl-p, ctrl-q.
    pty.write_all(b"\x10\x11")?;
    let status = pty.wait_exit(PTY_WAIT)?;
    let output = pty.output();
    ensure(status.success(), || {
        format!("detach exited with {status}: {output}")
    })?;
    ensure(output.contains("[detached from work]"), || {
        format!("detach output lacked notice: {output}")
    })
}

fn reattach_and_exit(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    let mut command = session.cli_command(&["vm", "shell", vm, "--session", SESSION_NAME])?;
    let mut pty = PtyChild::spawn(&mut command, 30, 100)?;
    pty.wait_for("[Ctrl+C detaches", PTY_WAIT)?;
    // Scrollback replay delivers prior output before any new command runs.
    pty.wait_for("SHELL_RESIZED:40 120", PTY_WAIT)?;
    pty.write_all(b"printf 'SHELL_%s:%s:%s\\n' REATTACH \"$SESSION_TAG\" \"$(stty size)\"\n")?;
    pty.wait_for("SHELL_REATTACH:kept-across-detach:30 100", PTY_WAIT)?;
    pty.write_all(b"exit 0\n")?;
    let status = pty.wait_exit(PTY_WAIT)?;
    let output = pty.output();
    ensure(status.success(), || {
        format!("reattached shell exited with {status}: {output}")
    })?;
    ensure(output.contains("[session work exited (code 0)"), || {
        format!("clean exit notice missing: {output}")
    })
}

fn session_row<'a>(sessions: &'a Value, name: &str) -> Option<&'a Value> {
    sessions.as_array()?.iter().find(|row| row["name"] == name)
}
