use anyhow::{Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn terminal(h: &Harness, id: &str) -> Result<()> {
    h.driver
        .execute(include_str!("web_shell_fixture.js"), vec![json!(id)])
        .await?;
    h.driver
        .execute("window.__webShell.fail=false", vec![])
        .await?;
    h.phone_viewport(390, 844).await?;
    h.driver
        .goto(format!("{}#vms/{id}/web-shell", h.url))
        .await?;
    h.element(By::Css(".shell-status[data-state='connected']"))
        .await?;
    h.driver.execute("window.__webShell.initialTerminal=window.__webShell.terminal;window.__webShell.sent=[];window.__webShell.initialSockets=window.__webShell.sockets.length", vec![]).await?;
    for (width, height) in [(320, 640), (844, 390), (390, 500), (390, 844)] {
        h.phone_viewport(width, height).await?;
        h.assert_reflow(&format!("shell-{width}x{height}")).await?;
    }
    let stable = h.driver.execute("return window.__webShell.initialTerminal===window.__webShell.terminal && window.__webShell.initialSockets===window.__webShell.sockets.length", vec![]).await?.convert::<bool>()?;
    ensure!(
        stable,
        "viewport changes recreated the terminal or connection"
    );
    h.click(By::Css("button[aria-label='Terminal Ctrl']"))
        .await?;
    h.driver.action_chain().send_keys("c").perform().await?;
    h.click(By::Css("button[aria-label='Terminal Tab']"))
        .await?;
    let input = h.driver.execute("return window.__webShell.sent.filter(f=>f.type==='input').flatMap(f=>Array.from(atob(f.data),c=>c.charCodeAt(0)))", vec![]).await?.convert::<Vec<u8>>()?;
    ensure!(
        input == [3, 9],
        "touch terminal keys duplicated or changed input: {input:?}"
    );
    h.click(By::Css("button[aria-label='Terminal Ctrl']"))
        .await?;
    h.driver.execute("const text=new DataTransfer();text.setData('text/plain','c');document.querySelector('.web-shell-terminal textarea').dispatchEvent(new ClipboardEvent('paste',{clipboardData:text,bubbles:true,cancelable:true}))", vec![]).await?;
    let pasted = h.driver.execute("return window.__webShell.sent.filter(f=>f.type==='input').map(f=>atob(f.data)).join('')", vec![]).await?.convert::<String>()?;
    ensure!(
        pasted == "\u{3}\tc",
        "one-character paste was changed by an armed modifier"
    );
    let sizes = h
        .driver
        .execute(
            "return window.__webShell.sent.filter(f=>f.type==='resize')",
            vec![],
        )
        .await?
        .convert::<Vec<serde_json::Value>>()?;
    ensure!(
        sizes.len() <= 8
            && sizes.iter().all(
                |s| s["rows"].as_u64().is_some_and(|v| (1..=500).contains(&v))
                    && s["cols"].as_u64().is_some_and(|v| (1..=500).contains(&v))
            ),
        "invalid or excessive terminal resizes: {sizes:?}"
    );
    h.screenshot("phone-terminal").await?;
    Ok(())
}
