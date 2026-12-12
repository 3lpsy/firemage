use crate::support::Harness;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

async fn create(h: &Harness, kind: &str) -> Result<Value> {
    Ok(h.client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({
        "name":format!("image-{kind}"), "kind":kind, "guest_agent":true,
            "rootfs":{"kind":"oci", "image":"registry.example/app:latest", "size_mib":512,
                "registry":{}, "connection":{"route":{"mode":"direct"},"dns":"server"}}
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

async fn open(h: &Harness, vm: &Value) -> Result<()> {
    h.driver
        .execute(include_str!("image_update_fixture.js"), vec![vm.clone()])
        .await?;
    let id = vm["id"].as_str().context("VM id")?;
    h.goto_route(&format!("/vms/{id}/storage/root-disk"))
        .await?;
    h.text("Guest helper").await?;
    Ok(())
}

pub async fn image_updates(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let persistent = create(h, "persistent").await?;
    open(h, &persistent).await?;
    h.button("Rebuild root disk").await?;
    h.wait_js(
        "String(document.querySelector('[role=dialog] button[type=submit]').disabled)",
        "true",
    )
    .await?;
    ensure!(h.value("root-disk-image").await? == "registry.example/app:latest");
    h.click(By::Id("root-rebuild-acknowledge")).await?;
    h.wait_js(
        "String(document.querySelector('[role=dialog] button[type=submit]').disabled)",
        "false",
    )
    .await?;
    super::responsive_forms::check(h, "root-disk-rebuild").await?;
    h.screenshot("image-update-persistent-dialog").await?;
    h.modal_button("Rebuild root disk").await?;
    h.wait_js("String(window.__imageUpdate.calls.length)", "1")
        .await?;
    let sent: Value = h
        .driver
        .execute("return window.__imageUpdate.calls[0]", vec![])
        .await?
        .convert()?;
    ensure!(sent["body"]["rootfs"] == persistent["spec"]["rootfs"]);
    ensure!(sent["body"]["start"] == false);
    ensure!(sent["revision"] == format!("\"{}\"", persistent["spec_revision"].as_str().unwrap()));
    h.modal_button("Close").await?;
    h.absent(By::Css("[role=dialog]")).await?;
    h.text("Pulling image and preparing replacement disk")
        .await?;
    h.button("View progress").await?;
    h.screenshot("image-update-progress").await?;
    h.driver
        .execute("window.__imageUpdate.finish()", vec![])
        .await?;
    h.text("Root disk rebuilt.").await?;
    h.modal_button("Close").await?;

    h.button("Rebuild root disk").await?;
    h.fill("root-disk-image", "registry.example/app:next")
        .await?;
    h.click(By::Id("root-rebuild-acknowledge")).await?;
    h.modal_button("Rebuild root disk").await?;
    h.wait_js("String(window.__imageUpdate.calls.length)", "2")
        .await?;
    h.driver
        .execute("window.__imageUpdate.finish(409)", vec![])
        .await?;
    h.text("VM configuration changed; reload before saving")
        .await?;
    ensure!(h.value("root-disk-image").await? == "registry.example/app:next");
    h.screenshot("image-update-revision-conflict").await?;
    h.modal_button("Cancel").await?;

    let job = create(h, "job").await?;
    open(h, &job).await?;
    h.button("Refresh base image").await?;
    h.absent(By::Id("root-rebuild-acknowledge")).await?;
    h.absent(By::Id("root-rebuild-start")).await?;
    h.text("The Job stays stopped.").await?;
    super::responsive_forms::check(h, "job-base-refresh").await?;
    h.screenshot("image-update-job-dialog").await?;
    h.modal_button("Refresh base image").await?;
    h.wait_js("String(window.__imageUpdate.calls.length)", "1")
        .await?;
    h.wait_js("String(window.__imageUpdate.calls[0].body.start)", "false")
        .await?;
    h.driver
        .execute("window.__imageUpdate.finish()", vec![])
        .await?;
    h.text("Base image refreshed. The Job is ready for its next run.")
        .await?;
    h.modal_button("Close").await?;
    h.driver
        .execute(
            "window.fetch=window.__imageUpdate.original;delete window.__imageUpdate",
            vec![],
        )
        .await?;
    Ok(())
}
