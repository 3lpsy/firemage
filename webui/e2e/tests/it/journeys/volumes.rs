use crate::support::Harness;
use anyhow::Result;
use serde_json::json;
use std::io::Write;
use thirtyfour::prelude::*;

const LOCKED: &str = "This volume has a disk, so its name is fixed and its size can only grow.";

/// Storage tab and form section for volumes on the stopped Persistent VM `id`. The harness never
/// boots a VM, so a sparse file stands in for the disk a start creates.
pub async fn storage(h: &Harness, id: &str) -> Result<()> {
    h.driver
        .goto(format!("{}/vms/{id}/attachments", h.url))
        .await?;
    h.element(By::XPath("//button[normalize-space(.)='Edit attachments']"))
        .await?;
    h.wait_js(
        "location.pathname",
        &format!("/vms/{id}/storage/attachments"),
    )
    .await?;
    h.button("Volumes").await?;
    h.text("No volumes.").await?;

    h.button("Edit volumes").await?;
    h.element(By::Css(".vm-editor-page")).await?;
    h.loaded().await?;
    h.button("+ Add volume").await?;
    h.fill("volume-name-0", "cache").await?;
    h.fill("volume-path-0", "/proc/cache").await?;
    h.fill("volume-size-0", "64").await?;
    h.button("Save configuration").await?;
    h.text("Volume 1: volume guest_path must be").await?;
    anyhow::ensure!(
        h.api(&format!("/v1/vms/{id}/volumes")).await? == json!([]),
        "an invalid volume was saved"
    );
    h.fill("volume-path-0", "/cache").await?;
    h.screenshot("vm-form-volumes").await?;
    h.button("Save configuration").await?;
    h.absent(By::Css(".vm-editor-page")).await?;
    let spec = &h.api(&format!("/v1/vms/{id}")).await?["spec"];
    anyhow::ensure!(
        spec["volumes"] == json!([{"name":"cache","size_mib":64,"guest_path":"/cache"}]),
        "volume did not save: {}",
        spec["volumes"]
    );

    let disk = plant(h, id)?;
    h.driver
        .goto(format!("{}/vms/{id}/storage/volumes", h.url))
        .await?;
    h.text("/cache").await?;
    h.element(By::XPath("//button[normalize-space(.)='Delete disk']"))
        .await?;
    h.absent(By::XPath("//*[contains(text(),'Created on next start')]"))
        .await?;
    h.screenshot("vm-storage-volumes").await?;
    let row = h.driver.execute("const row=document.querySelector('.vm-attached-files .compact-table tbody tr'); return {height:row?.getBoundingClientRect().height,button:row?.querySelector('button')?.getBoundingClientRect().height}", vec![]).await?;
    anyhow::ensure!(
        row.json()["height"]
            .as_f64()
            .is_some_and(|height| height <= 45.0)
            && row.json()["button"]
                .as_f64()
                .is_some_and(|height| height <= 28.0),
        "volume delete action increased row height: {:?}",
        row.json()
    );
    h.button("Delete disk").await?;
    h.modal_button("Delete disk").await?;
    h.text("Created on next start").await?;
    anyhow::ensure!(!disk.exists(), "Delete disk kept the file");

    // A disk fixes the row's name and removal, and its size only grows, until the form
    // re-reads the volumes after the disk is gone.
    plant(h, id)?;
    h.driver.goto(format!("{}/vms/{id}/edit", h.url)).await?;
    h.text(LOCKED).await?;
    let remove = By::Css("button[aria-label='Remove volume 1']");
    for (by, label) in [
        (By::Id("volume-name-0"), "name"),
        (remove.clone(), "remove"),
    ] {
        anyhow::ensure!(
            !h.driver.find(by).await?.is_enabled().await?,
            "locked volume {label} was editable"
        );
    }
    let size = h.driver.find(By::Id("volume-size-0")).await?;
    anyhow::ensure!(
        size.is_enabled().await? && size.attr("min").await?.as_deref() == Some("64"),
        "a volume with a disk did not offer growth from its saved size"
    );
    h.client
        .delete(format!("{}/v1/vms/{id}/volumes/cache", h.url))
        .bearer_auth(&h.token)
        .send()
        .await?
        .error_for_status()?;
    h.click(By::Css("button[aria-label='Refresh volumes']"))
        .await?;
    h.absent(By::XPath(format!("//*[contains(text(),'{LOCKED}')]")))
        .await?;
    h.click(remove).await?;
    h.absent(By::Id("volume-name-0")).await?;
    h.button("Save configuration").await?;
    h.absent(By::Css(".vm-editor-page")).await?;
    let spec = &h.api(&format!("/v1/vms/{id}")).await?["spec"];
    anyhow::ensure!(spec.get("volumes").is_none(), "volume was not removed");
    Ok(())
}

/// Plants a sparse 64 MiB disk with 1 MiB written; `define` does not create the VM directory.
fn plant(h: &Harness, id: &str) -> Result<std::path::PathBuf> {
    let directory = h.vm_directory(id);
    std::fs::create_dir_all(&directory)?;
    let disk = directory.join("volume-cache.ext4");
    let mut file = std::fs::File::create(&disk)?;
    file.write_all(&vec![0xa5; 1 << 20])?;
    file.set_len(64 << 20)?;
    Ok(disk)
}
