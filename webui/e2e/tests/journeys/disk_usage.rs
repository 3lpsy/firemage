use anyhow::Result;
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn verify(h: &Harness) -> Result<()> {
    h.text("DISK USAGE").await?;
    h.text("120.0 MiB").await?;
    let icon = h
        .element(By::Css("button[aria-label='About Disk usage for run #2']"))
        .await?;
    let original = h.driver.current_url().await?;
    icon.click().await?;
    h.element(By::Css("[role='dialog']")).await?;
    h.text("1.8 GiB").await?;
    h.text("8.0 GiB").await?;
    anyhow::ensure!(
        h.driver.current_url().await? == original,
        "disk info navigated to serial"
    );
    h.screenshot("run-disk-usage").await?;
    h.driver
        .action_chain()
        .send_keys(Key::Escape)
        .perform()
        .await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.wait_js(
        "document.activeElement?.getAttribute('aria-label')",
        "About Disk usage for run #2",
    )
    .await?;
    icon.send_keys(Key::Enter).await?;
    h.element(By::Css("[role='dialog']")).await?;
    h.click(By::Css("button[aria-label='Close dialog']"))
        .await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.click(By::Css("button[aria-label='About Disk usage for run #1']"))
        .await?;
    h.text("96.0 MiB allocated").await?;
    h.text("This filesystem cannot report the sharing breakdown reliably.")
        .await?;
    h.screenshot("run-disk-usage-unknown-sharing").await?;
    h.click(By::Css("button[aria-label='Close dialog']"))
        .await?;
    h.absent(By::Css("[role='dialog']")).await?;
    Ok(())
}
