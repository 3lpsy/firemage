use crate::support::Harness;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn root_disk(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let vm: Value = h
        .client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"name":"grow-root", "kind":"persistent",
            "kernel":{"kind":"kernel", "name":"vmlinux"},
            "rootfs":{"kind":"oci", "image":"registry.example/build:1", "size_mib":32768,"connection":{"route":{"mode":"direct"}}},
            "environment":{"KEEP":"original"}}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let id = vm["id"].as_str().context("VM id")?;
    h.driver
        .goto(format!("{}/vms/{id}/storage/root-disk", h.url))
        .await?;
    h.text("Configured capacity").await?;
    h.wait_js(
        "[...document.querySelectorAll('.sub-tab-bar button')].map(x=>x.textContent).join(',')",
        "Attachments,Mounts,Volumes,Root Disk",
    )
    .await?;
    h.button("Overview").await?;
    h.button("Storage").await?;
    h.wait_js("location.pathname", &format!("/vms/{id}/storage/root-disk"))
        .await?;
    h.button("Increase size").await?;
    h.fill("root-disk-size", "16384").await?;
    h.button("Save size").await?;
    h.text("Root disks cannot shrink.").await?;
    h.fill("root-disk-size", "65537").await?;
    h.button("Save size").await?;
    h.text("Root disk size must be 16-65536 MiB.").await?;
    h.fill("root-disk-size", "65536").await?;
    let mut concurrent = vm["spec"].clone();
    concurrent["environment"]["KEEP"] = "updated elsewhere".into();
    h.api_put(
        &format!("/v1/vms/{id}"),
        &concurrent,
        vm["spec_revision"].as_str(),
    )
    .await?;
    h.button("Save size").await?;
    h.text("VM configuration changed; reload before saving")
        .await?;
    ensure!(h.api(&format!("/v1/vms/{id}")).await?["spec"]["rootfs"]["size_mib"] == 32768);
    h.button("Cancel").await?;
    h.driver.refresh().await?;
    h.button("Increase size").await?;
    h.fill("root-disk-size", "65536").await?;
    super::responsive_forms::check(h, "root-disk-resize").await?;
    h.screenshot("root-disk-increase").await?;
    h.button("Save size").await?;
    h.absent(By::Id("root-disk-size")).await?;
    h.text("65536 MiB (64 GiB)").await?;
    let saved = h.api(&format!("/v1/vms/{id}")).await?;
    ensure!(saved["spec"]["rootfs"]["size_mib"] == 65536);
    ensure!(saved["spec"]["rootfs"]["image"] == vm["spec"]["rootfs"]["image"]);
    ensure!(saved["spec"]["environment"]["KEEP"] == "updated elsewhere");
    ensure!(
        !h.visible_element(By::XPath("//button[normalize-space(.)='Increase size']"))
            .await?
            .is_enabled()
            .await?
    );
    h.screenshot("root-disk-capacity").await?;
    Ok(())
}
