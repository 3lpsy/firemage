use super::web_shell_sessions::{control, ensure_last_ticket, status, tab};
use crate::support::Harness;
use anyhow::Result;
use thirtyfour::prelude::*;

// Runs on the fixture of `web_shell.rs` after `web_shell_sessions`, disconnected on the
// ephemeral shell. `codex` is configured with its own working directory.
const SETUP: &str = r#"const fixture = window.__webShell; fixture.added = []; fixture.sessions = [];
fixture.webTerminal = {command: ['/bin/sh', '-i'], user: 'agent', sessions: {codex: {command: ['/usr/local/bin/codex'], cwd: '/work'}}};"#;

/// `+` copies a configured session into New session, Launch adds and attaches it, and `x`
/// deletes it after confirmation. Configured sessions have no `x`.
pub async fn added_sessions(h: &Harness) -> Result<()> {
    h.driver.execute(SETUP, vec![]).await?;
    h.click(control("Reconnect")).await?;
    status(h, "Connected").await?;
    h.element(tab("codex")).await?;
    h.absent(By::Css("button[aria-label='Delete session codex']"))
        .await?;
    h.click(By::Css("button[aria-label='New session']")).await?;
    h.select_value("shell-new-from", "codex").await?;
    h.fill("shell-new-name", "codex").await?;
    h.text("A session named codex already exists on this VM.")
        .await?;
    h.fill("shell-new-name", "codex-web").await?;
    h.click(By::Css("button[aria-controls='shell-new-launch']"))
        .await?;
    anyhow::ensure!(h.value("shell-new-program").await? == "/usr/local/bin/codex");
    anyhow::ensure!(h.value("shell-new-cwd").await? == "/work");
    h.button("+ Argument").await?;
    h.fill("shell-new-arg-0", "--search").await?;
    h.fill("shell-new-cwd", "/work/web").await?;
    h.screenshot("web-shell-new-session").await?;
    h.modal_button("Launch").await?;
    status(h, "Attached").await?;
    // The definition keeps argv as typed and leaves the default user implicit; the ticket
    // names only the session.
    let added = h
        .driver
        .execute("return window.__webShell.addBodies.at(-1)", vec![])
        .await?;
    let expected = serde_json::json!({"name": "codex-web",
        "command": ["/usr/local/bin/codex", "--search"], "cwd": "/work/web"});
    anyhow::ensure!(added.json() == &expected, "added {}", added.json());
    ensure_last_ticket(h, r#"{"session":"codex-web"}"#).await?;
    h.text("added, in /work/web").await?;
    h.click(By::Css("button[aria-label='Delete session codex-web']"))
        .await?;
    h.modal_button("Delete session").await?;
    h.absent(tab("codex-web")).await?;
    let deleted = h
        .driver
        .execute("return window.__webShell.deleted", vec![])
        .await?
        .convert::<Vec<String>>()?;
    anyhow::ensure!(deleted == ["codex-web"], "deleted {deleted:?}");
    // Deleting the open session falls back to the ephemeral shell.
    status(h, "Connected").await?;
    h.click(control("Disconnect")).await?;
    status(h, "Disconnected").await?;
    h.driver
        .execute(
            "const f = window.__webShell; delete f.webTerminal; f.sessions = []; f.added = []",
            vec![],
        )
        .await?;
    Ok(())
}
