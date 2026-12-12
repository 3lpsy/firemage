use crate::support::Harness;
use anyhow::{Context, Result};
use thirtyfour::prelude::*;

pub async fn serial(h: &Harness, vm_id: &str, screenshot: &str) -> Result<()> {
    let directory = h
        .config_path
        .parent()
        .context("fixture directory")?
        .join("data/vms")
        .join(vm_id);
    std::fs::create_dir_all(&directory)?;
    // Enough lines to overflow the console, so landing at its end is observable.
    let filler: String = (1..=80).map(|n| format!("boot line {n}\r\n")).collect();
    std::fs::write(
        directory.join("serial.log"),
        format!("{filler}guest-console-ready\r\n\x1b[31mred guest text\x1b[0m\r\n"),
    )?;
    std::fs::write(directory.join("firecracker.log"), "host-api-diagnostic")?;
    std::fs::write(
        directory.join("firecracker-stderr.log"),
        "host-process-stderr",
    )?;
    std::fs::write(directory.join("console.log"), "legacy-combined-history")?;
    set_terminal(h, vm_id, true).await?;
    h.button("Logs").await?;
    h.button("Serial Output").await?;
    h.text("guest-console-ready").await?;
    console_follows_end(h).await?;
    // Back to the two-line log the copy checks below expect; the next refresh picks it up.
    std::fs::write(
        directory.join("serial.log"),
        "guest-console-ready\r\n\x1b[31mred guest text\x1b[0m\r\n",
    )?;
    h.absent(By::XPath("//pre[contains(text(),'boot line 80')]"))
        .await?;
    h.absent(By::XPath("//pre[contains(text(),'host-api-diagnostic')]"))
        .await?;
    h.button("View legacy combined output").await?;
    h.text("Legacy combined output").await?;
    h.text("legacy-combined-history").await?;
    h.button("Back to separate stream").await?;
    super::serial_connection::connection(h, vm_id, screenshot).await?;
    set_terminal(h, vm_id, false).await?;
    h.button("Advanced").await?;
    h.button("Firecracker Logs").await?;
    h.text("host-api-diagnostic").await?;
    h.text("host-process-stderr").await?;
    h.absent(By::XPath("//pre[contains(text(),'guest-console-ready')]"))
        .await?;
    Ok(())
}

async fn set_terminal(h: &Harness, id: &str, enabled: bool) -> Result<()> {
    let path = format!("/v1/vms/{id}");
    let mut spec = h.api(&path).await?["spec"].clone();
    spec["terminal"] = enabled.into();
    h.client
        .put(format!("{}{}", h.url, path))
        .bearer_auth(&h.token)
        .json(&spec)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

/// The serial console opens scrolled to its end and stays where the reader scrolls it.
async fn console_follows_end(h: &Harness) -> Result<()> {
    let position = "const pre=document.querySelector('.log-term-body'); return [pre.scrollTop, pre.clientHeight, pre.scrollHeight];";
    let at_end = |value: serde_json::Value| -> Result<bool> {
        let v: Vec<f64> = serde_json::from_value(value)?;
        anyhow::ensure!(v[2] > v[1], "serial console does not overflow: {v:?}");
        Ok(v[0] + v[1] + 2.0 >= v[2])
    };
    let value = h.driver.execute(position, vec![]).await?.json().clone();
    anyhow::ensure!(at_end(value)?, "serial console did not open at its end");
    h.driver
        .execute(
            "const pre=document.querySelector('.log-term-body'); pre.scrollTop = 0; pre.dispatchEvent(new Event('scroll'));",
            vec![],
        )
        .await?;
    tokio::time::sleep(std::time::Duration::from_millis(2600)).await;
    let value = h.driver.execute(position, vec![]).await?.json().clone();
    anyhow::ensure!(
        !at_end(value)?,
        "refresh pulled a scrolled-up console back to the end"
    );
    Ok(())
}
