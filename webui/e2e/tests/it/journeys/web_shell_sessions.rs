use crate::support::Harness;
use anyhow::Result;
use thirtyfour::prelude::*;

// Runs on the fixture of `web_shell.rs`, left disconnected on the ephemeral shell.
const SETUP: &str = r#"const fixture = window.__webShell; delete fixture.readiness;
fixture.webTerminal = {command: ['/bin/sh', '-i'], user: 'agent', sessions: {claude: {command: ['/usr/local/bin/claude']}}};
fixture.sessions = [{name: 'work', state: 'running', attached: false, rows: 24, cols: 80, started: 1, program: '/bin/sh'}];"#;

/// Start, detach, reattach after a takeover, the full-screen route and Kill.
pub async fn sessions(h: &Harness, id: &str) -> Result<()> {
    h.driver.execute(SETUP, vec![]).await?;
    // The VM poll brings the configured session; a new connection refreshes the list.
    h.click(control("Reconnect")).await?;
    status(h, "Connected").await?;
    h.click(tab("claude")).await?;
    h.text("claude · agent · not started · /usr/local/bin/claude")
        .await?;
    status(h, "Not started").await?;
    h.click(control("Start")).await?;
    status(h, "Attached").await?;
    ensure_last_ticket(h, r#"{"session":"claude"}"#).await?;
    h.click(control("Detach")).await?;
    status(h, "Detached").await?;
    h.click(control("Reattach")).await?;
    status(h, "Attached").await?;
    h.driver
        .execute(
            "window.__webShell.sockets.at(-1).onmessage({data: JSON.stringify({type: 'detached', reason: 'taken-over'})})",
            vec![],
        )
        .await?;
    status(h, "Taken over by another client").await?;
    h.screenshot("web-shell-taken-over").await?;
    h.click(control("Reattach")).await?;
    status(h, "Attached").await?;
    full_screen(h, id).await?;
    h.click(tab("work")).await?;
    status(h, "Attached").await?;
    h.button("Kill").await?;
    h.modal_button("Kill session").await?;
    status(h, "Session exited and was removed").await?;
    h.absent(By::XPath("//button[normalize-space(.)='Kill']"))
        .await?;
    let killed = h
        .driver
        .execute("return window.__webShell.killed", vec![])
        .await?
        .convert::<Vec<String>>()?;
    anyhow::ensure!(killed == ["work"], "killed {killed:?}");
    h.driver
        .execute(
            "delete window.__webShell.webTerminal; window.__webShell.sessions = []",
            vec![],
        )
        .await?;
    h.click(tab("Ephemeral shell")).await?;
    status(h, "Connected").await?;
    h.click(control("Disconnect")).await?;
    status(h, "Disconnected").await?;
    late_main(h, id).await?;
    Ok(())
}

async fn late_main(h: &Harness, id: &str) -> Result<()> {
    h.driver.execute(
        "const f=window.__webShell; f.workload={tty:true}; f.sessions=[]; f.beforeMainPosts=f.posts; history.pushState(null,'',`/vms/${arguments[0]}/shell/main`); window.dispatchEvent(new PopStateEvent('popstate'));",
        vec![serde_json::json!(id)],
    ).await?;
    status(h, "Starting").await?;
    h.wait_js(
        "String(window.__webShell.posts === window.__webShell.beforeMainPosts)",
        "true",
    )
    .await?;
    h.driver.execute(
        "window.__webShell.sessions=[{name:'main',state:'running',attached:false,rows:24,cols:80,started:1,program:'/bin/sh'}]",
        vec![],
    ).await?;
    // No navigation or shell event drives this transition; the waiting list must refresh.
    status(h, "Attached").await?;
    ensure_last_ticket(h, r#"{"main":true}"#).await?;
    h.wait_js(
        "String(window.__webShell.posts === window.__webShell.beforeMainPosts + 1)",
        "true",
    )
    .await?;
    h.click(control("Detach")).await?;
    status(h, "Detached").await?;
    h.driver.execute(
        "delete window.__webShell.workload; window.__webShell.sessions=[]; history.pushState(null,'',`/vms/${arguments[0]}/web-shell`); window.dispatchEvent(new PopStateEvent('popstate'));",
        vec![serde_json::json!(id)],
    ).await?;
    status(h, "Connected").await?;
    h.click(control("Disconnect")).await?;
    status(h, "Disconnected").await?;
    Ok(())
}

// The panel links the selected session's full-screen route, which drops the app chrome.
async fn full_screen(h: &Harness, id: &str) -> Result<()> {
    h.click(tab("work")).await?;
    status(h, "Attached").await?;
    let link = h
        .element(By::Css("a[aria-label='Open Web Shell full screen']"))
        .await?;
    let href = link.attr("href").await?.unwrap_or_default();
    anyhow::ensure!(
        href == format!("/vms/{id}/shell/work"),
        "full screen link {href}"
    );
    link.click().await?;
    h.element(By::Css(".web-shell-full .web-shell-terminal"))
        .await?;
    h.absent(By::Css(".sidebar")).await?;
    status(h, "Attached").await?;
    ensure_last_ticket(h, r#"{"session":"work"}"#).await?;
    h.screenshot("web-shell-full-screen").await?;
    // The terminal fills the window, so a smaller window refits it to fewer columns.
    let cols = "window.__webShell.terminal.cols";
    let before = h.driver.execute(&format!("return {cols}"), vec![]).await?;
    let before = before.convert::<u32>()?;
    h.driver.set_window_rect(0, 0, 900, 1000).await?;
    let refit = h
        .wait_js(&format!("String({cols} < {before})"), "true")
        .await;
    h.driver.set_window_rect(0, 0, 1440, 1000).await?;
    refit?;
    h.click(By::Css(".web-shell-full a.shell-back")).await?;
    h.element(By::Css(".sidebar")).await?;
    status(h, "Attached").await?;
    ensure_last_ticket(h, r#"{"session":"work"}"#).await?;
    // Leaving full screen closed its socket; every reattach before it closed the previous one.
    let open = "String(window.__webShell.sockets.filter(socket => !socket.closed).length)";
    h.wait_js(open, "1").await?;
    Ok(())
}

pub(super) fn tab(label: &str) -> By {
    By::XPath(format!(
        "//*[@aria-label='Shell sessions' or contains(@class,'shell-tabs')]//button[normalize-space(.)='{label}']"
    ))
}

pub(super) fn control(verb: &str) -> By {
    By::Css(format!("button[aria-label='{verb} Web Shell']"))
}

pub(super) async fn status(h: &Harness, text: &str) -> Result<()> {
    h.element(By::XPath(format!(
        "//span[@role='status' and normalize-space(.)=\"{text}\"]"
    )))
    .await?;
    Ok(())
}

pub(super) async fn ensure_last_ticket(h: &Harness, body: &str) -> Result<()> {
    let last = h
        .driver
        .execute(
            "return JSON.stringify(window.__webShell.bodies.at(-1))",
            vec![],
        )
        .await?
        .convert::<String>()?;
    anyhow::ensure!(last == body, "last ticket request {last}");
    Ok(())
}
