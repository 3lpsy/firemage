use crate::support::Harness;
use anyhow::{Result, ensure};
use thirtyfour::prelude::*;

pub async fn updater(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    h.driver
        .execute(include_str!("updater_fixture.js"), vec![])
        .await?;
    h.driver.execute("history.pushState(null,'','/host');window.dispatchEvent(new PopStateEvent('popstate'));", vec![]).await?;
    h.button("Check for updates").await?;
    h.element(By::XPath(
        "//button[normalize-space(.)='Check for updates']",
    ))
    .await?;
    h.absent(By::Css(".modal")).await?;
    h.driver
        .execute("window.__updater.available=true", vec![])
        .await?;
    h.button("Check for updates").await?;
    h.text("Update Firemage").await?;
    h.text("Signed updates").await?;
    ensure!(
        !h.visible_element(By::XPath(
            "//*[@role='dialog']//button[normalize-space(.)='Update']"
        ))
        .await?
        .is_enabled()
        .await?,
        "running VMs must disable installation"
    );
    h.wait_js("String(window.__unsafeNotes === undefined)", "true")
        .await?;
    h.screenshot("updater-running-desktop").await?;
    h.phone_viewport(360, 760).await?;
    h.assert_reflow("updater-running-mobile").await?;
    h.screenshot("updater-running-mobile").await?;
    h.modal_button("Close").await?;
    h.driver
        .execute("window.__updater.notes=null", vec![])
        .await?;
    h.button("Check for updates").await?;
    h.text("Could not load release notes.").await?;
    h.driver
        .execute("window.__updater.running=false", vec![])
        .await?;
    h.wait_js("String(Array.from(document.querySelectorAll('[role=dialog] button')).find(b=>b.textContent.trim()==='Update')?.disabled)","false").await?;
    h.assert_reflow("updater-stopped-mobile").await?;
    h.screenshot("updater-stopped-mobile").await?;
    h.modal_button("Update").await?;
    h.text("Firemage updated successfully.").await?;
    h.wait_js("String(window.__updater.installs)", "1").await?;
    h.modal_button("Close").await?;
    h.driver.execute("history.pushState(null,'','/vms');window.dispatchEvent(new PopStateEvent('popstate'));", vec![]).await?;
    h.absent(By::XPath(
        "//button[normalize-space(.)='Check for updates']",
    ))
    .await?;
    h.driver.execute("history.pushState(null,'','/host');window.dispatchEvent(new PopStateEvent('popstate'));", vec![]).await?;
    h.click(By::Css("button[aria-label='Last update']")).await?;
    h.text("Version 99.0.0: complete").await?;
    h.text("Firemage updated successfully.").await?;
    Ok(())
}
