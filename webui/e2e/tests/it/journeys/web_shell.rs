use crate::support::Harness;
use anyhow::Result;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn connection(h: &Harness, id: &str) -> Result<()> {
    h.button("Web Shell").await?;
    h.text("Start the VM to open a shell.").await?;
    h.driver
        .execute(include_str!("web_shell_fixture.js"), vec![json!(id)])
        .await?;
    h.navigate("Virtual machines").await?;
    h.goto_route(&format!("/vms/{id}")).await?;
    h.button("Web Shell").await?;
    h.text("Connection failed").await?;
    h.click(By::Css("button[aria-label='Reconnect Web Shell']"))
        .await?;
    h.element(By::Css(".shell-status[data-state='connected']"))
        .await?;
    h.element(By::Css(".web-shell-terminal .xterm-fg-1"))
        .await?;
    h.driver
        .execute(
            "document.querySelector('.web-shell-terminal textarea').focus()",
            vec![],
        )
        .await?;
    h.driver
        .action_chain()
        .send_keys("echo shell\n")
        .perform()
        .await?;
    let frames = h
        .driver
        .execute("return window.__webShell.sent", vec![])
        .await?
        .convert::<serde_json::Value>()?;
    anyhow::ensure!(
        frames
            .as_array()
            .unwrap()
            .iter()
            .any(|frame| frame["type"] == "input"),
        "shell input was not sent"
    );
    anyhow::ensure!(
        frames
            .as_array()
            .unwrap()
            .iter()
            .any(|frame| frame["type"] == "resize"),
        "shell size was not sent"
    );
    let control = h
        .element(By::Css(
            ".vm-tab-heading button[aria-label='Disconnect Web Shell']",
        ))
        .await?;
    anyhow::ensure!(
        control.text().await?.trim().is_empty(),
        "shell connection control is not icon-only"
    );
    super::clipboard::terminal_copy(h, "window.__webShell.terminal", "guest-shell-ready\n$ ")
        .await?;
    // With nothing selected, Ctrl+C is the guest's interrupt.
    h.driver.execute("window.__webShell.sent = []; window.__webShell.terminal.clearSelection(); window.__webShell.terminal.focus()", vec![]).await?;
    h.driver
        .action_chain()
        .key_down(Key::Control)
        .send_keys("c")
        .key_up(Key::Control)
        .perform()
        .await?;
    let interrupted = h.driver.execute("return window.__webShell.sent.filter(frame => frame.type === 'input').flatMap(frame => Array.from(atob(frame.data), byte => byte.charCodeAt(0)))", vec![]).await?.convert::<Vec<u8>>()?;
    anyhow::ensure!(
        interrupted == [3],
        "Ctrl+C did not send exactly one interrupt: {interrupted:?}"
    );
    h.screenshot("web-shell-connected").await?;
    super::clipboard::wrapped_copy(h, "window.__webShell.terminal").await?;
    let flood = h
        .driver
        .execute_async(include_str!("web_shell_flood.js"), vec![])
        .await?
        .convert::<String>()?;
    anyhow::ensure!(flood == "ok", "shell flow control failed: {flood}");
    h.click(By::Css("button[aria-label='Disconnect Web Shell']"))
        .await?;
    h.text("Disconnected").await?;
    h.text("flow-control-test").await?;
    pending_connection(h, false).await?;
    // A named session answers `attached`, which the browser treats like `ready`.
    h.driver
        .execute(
            "window.__webShell.readiness = {type: 'attached', session: 'work', created: false}",
            vec![],
        )
        .await?;
    h.click(By::Css("button[aria-label='Reconnect Web Shell']"))
        .await?;
    h.element(By::Css(".shell-status[data-state='connected']"))
        .await?;
    h.click(By::Css("button[aria-label='Disconnect Web Shell']"))
        .await?;
    super::web_shell_sessions::sessions(h, id).await?;
    super::web_shell_added::added_sessions(h).await?;
    pending_connection(h, true).await?;
    h.absent(By::Css(".web-shell-terminal")).await?;
    let closed = h
        .driver
        .execute(
            "return window.__webShell.sockets.every(socket => socket.closed)",
            vec![],
        )
        .await?
        .convert::<bool>()?;
    anyhow::ensure!(closed, "leaving Web Shell did not close its connection");
    h.driver.execute("window.fetch = window.__webShell.original; window.WebSocket = window.__webShell.OriginalSocket; window.Terminal = window.__webShell.OriginalTerminal; delete window.__webShell", vec![]).await?;
    Ok(())
}

async fn pending_connection(h: &Harness, leave_tab: bool) -> Result<()> {
    h.driver
        .execute("window.__webShell.deferNext = true", vec![])
        .await?;
    h.click(By::Css("button[aria-label='Reconnect Web Shell']"))
        .await?;
    h.text("Connecting…").await?;
    if leave_tab {
        h.button("Overview").await?;
    } else {
        h.click(By::Css("button[aria-label='Disconnect Web Shell']"))
            .await?;
        h.text("Disconnected").await?;
    }
    let safe = h.driver.execute_async(
        "const done = arguments[arguments.length - 1], fixture = window.__webShell, count = fixture.sockets.length; if (!fixture.resolvePending) throw Error('No pending shell request'); fixture.resolvePending(); requestAnimationFrame(() => requestAnimationFrame(() => done(fixture.pendingSignal.aborted && fixture.sockets.length === count)));",
        vec![],
    ).await?.convert::<bool>()?;
    anyhow::ensure!(safe, "a cancelled shell request created a late socket");
    Ok(())
}
