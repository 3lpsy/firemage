use anyhow::Result;
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn copy(h: &Harness, label: &str, expected: &str) -> Result<()> {
    h.driver.execute(r#"
        window.__copiedText = null;
        Object.defineProperty(navigator, 'clipboard', {configurable:true, value:{
            writeText: async text => { window.__copiedText = text; },
            write: async items => { window.__copiedText = await (await items[0].getType('text/plain')).text(); }
        }});
    "#, vec![]).await?;
    h.element(By::Css(format!("button[aria-label='{label}']")))
        .await?
        .click()
        .await?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let copied = h
            .driver
            .execute("return window.__copiedText", vec![])
            .await?;
        if let Some(copied) = copied.json().as_str() {
            anyhow::ensure!(
                copied == expected,
                "clipboard content did not match {label}"
            );
            return Ok(());
        }
        anyhow::ensure!(
            tokio::time::Instant::now() < deadline,
            "copy did not complete: {label}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

pub async fn terminal_copy(h: &Harness, terminal: &str, output: &str) -> Result<()> {
    h.driver
        .execute(&format!("{terminal}.select(6, 0, 5)"), vec![])
        .await?;
    let selection = h
        .driver
        .execute(&format!("return {terminal}.getSelection()"), vec![])
        .await?
        .convert::<String>()?;
    anyhow::ensure!(!selection.is_empty(), "terminal fixture has no selection");
    copy(h, "Copy selection", &selection).await?;
    anyhow::ensure!(
        h.element(By::Css("button[aria-label='Copy selection']"))
            .await?
            .attr("title")
            .await?
            .as_deref()
            == Some("Copy selection"),
        "copy tooltip did not follow selection"
    );
    for insert in [false, true] {
        h.driver
            .execute(
                &format!(
                    r#"
            window.__terminalCopyWrites = [];
            navigator.clipboard.writeText = async text => window.__terminalCopyWrites.push(text);
            {terminal}.focus();
        "#
                ),
                vec![],
            )
            .await?;
        let keys = h.driver.action_chain().key_down(Key::Control);
        if insert {
            keys.send_keys(Key::Insert)
                .key_up(Key::Control)
                .perform()
                .await?;
        } else {
            keys.key_down(Key::Shift)
                .send_keys("c")
                .key_up(Key::Shift)
                .key_up(Key::Control)
                .perform()
                .await?;
        }
        h.text("Copied").await?;
        let writes = h
            .driver
            .execute("return window.__terminalCopyWrites", vec![])
            .await?
            .convert::<Vec<String>>()?;
        anyhow::ensure!(
            writes == [selection.clone()],
            "terminal shortcut wrote {writes:?}"
        );
    }
    h.driver.execute(&format!("navigator.clipboard.writeText = async () => {{ throw new Error('Permission denied'); }}; {terminal}.focus()"), vec![]).await?;
    h.driver
        .action_chain()
        .key_down(Key::Control)
        .key_down(Key::Shift)
        .send_keys("c")
        .key_up(Key::Shift)
        .key_up(Key::Control)
        .perform()
        .await?;
    h.element(By::XPath(
        "//span[contains(@class,'clipboard-feedback') and text()='Permission denied']",
    ))
    .await?;
    h.driver
        .execute(&format!("{terminal}.clearSelection()"), vec![])
        .await?;
    copy(h, "Copy output", output).await?;
    h.driver
        .execute(
            &format!(
                r#"
        window.__terminalCopyWrites = [];
        navigator.clipboard.writeText = async text => window.__terminalCopyWrites.push(text);
        {terminal}.focus();
    "#
            ),
            vec![],
        )
        .await?;
    h.driver
        .action_chain()
        .key_down(Key::Control)
        .send_keys(Key::Insert)
        .key_up(Key::Control)
        .perform()
        .await?;
    let writes = h
        .driver
        .execute("return window.__terminalCopyWrites", vec![])
        .await?
        .convert::<Vec<String>>()?;
    anyhow::ensure!(
        writes.is_empty(),
        "empty selection triggered keyboard copying"
    );
    Ok(())
}
