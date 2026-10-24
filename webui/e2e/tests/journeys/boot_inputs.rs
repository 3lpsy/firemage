use anyhow::{Context, Result};
use firemage_webui_e2e::Harness;
use std::io::Write;
use thirtyfour::prelude::*;

pub async fn boot_inputs(h: &Harness) -> Result<()> {
    super::environment::variables(h).await?;
    h.button("Boot").await?;
    h.button("Boot files").await?;
    h.button("Configure boot inputs").await?;
    h.loaded().await?;
    h.button("+ Add boot file").await?;
    h.fill("boot-0-path", "runner-config").await?;
    h.fill("boot-0-destination", "/etc/runner/config.json")
        .await?;
    h.fill("boot-0-uid", "1000").await?;
    h.fill("boot-0-gid", "1000").await?;
    h.fill("boot-0-_mode", "0600").await?;
    h.fill("boot-0-content", "{\"enabled\":true}").await?;
    let mut upload = tempfile::NamedTempFile::new()?;
    upload.write_all(&[0, 255, 1, 254])?;
    h.button("+ Add boot file").await?;
    h.driver.execute(r#"
        const read = FileReader.prototype.readAsArrayBuffer;
        const buffer = Blob.prototype.arrayBuffer;
        FileReader.prototype.readAsArrayBuffer = function(file) {
            window.auditBootReadRelease = () => read.call(this, file);
        };
        Blob.prototype.arrayBuffer = function() {
            return new Promise(resolve => { window.auditBootReadRelease = () => resolve(buffer.call(this)); });
        };
        window.auditBootReadRestore = () => {
            FileReader.prototype.readAsArrayBuffer = read;
            Blob.prototype.arrayBuffer = buffer;
        };
    "#, vec![]).await?;
    h.element(By::Id("boot-1-upload"))
        .await?
        .send_keys(upload.path().to_string_lossy().as_ref())
        .await?;
    h.wait_js(
        "String(typeof window.auditBootReadRelease === 'function')",
        "true",
    )
    .await?;
    anyhow::ensure!(
        !h.visible_element(By::Css("button[aria-label='Remove boot file 1']"))
            .await?
            .is_enabled()
            .await?
            && !h
                .visible_element(By::Css("[role=dialog] button[type=submit]"))
                .await?
                .is_enabled()
                .await?,
        "boot upload must lock row removal and save until bytes finish reading"
    );
    h.driver
        .execute(
            "window.auditBootReadRestore(); window.auditBootReadRelease()",
            vec![],
        )
        .await?;
    h.wait_js(
        "String(document.querySelector('#boot-1-content')?.value === 'AP8B/g==')",
        "true",
    )
    .await?;
    h.fill("boot-1-path", "binary.dat").await?;
    h.fill("boot-1-destination", "/var/lib/runner/binary.dat")
        .await?;
    super::userdata::ownership(h).await?;
    super::userdata::editor(h, "boot-userdata").await?;
    h.fill(
        "boot-userdata",
        "#!/bin/sh\nprintf '%s' \"$REGION\" > /tmp/region\n",
    )
    .await?;
    super::clipboard::copy(h, "Copy userdata input", &h.value("boot-userdata").await?).await?;
    h.screenshot("boot-editor").await?;
    h.modal_button("Save boot inputs").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.text("/etc/runner/config.json").await?;
    let vms = h.api("/v1/vms").await?;
    let spec = &vms[0]["spec"];
    let script = spec["userdata"].as_str().expect("saved userdata");
    h.button("Userdata").await?;
    super::clipboard::copy(h, "Copy userdata script", script).await?;
    let painted = h
        .element(By::Css("#boot-userdata-script .tok-comment"))
        .await?;
    anyhow::ensure!(
        painted.text().await? == "#!/bin/sh",
        "saved userdata was not highlighted"
    );
    h.screenshot("boot-userdata-script").await?;
    h.button("Edit userdata").await?;
    h.loaded().await?;
    anyhow::ensure!(
        h.value("boot-userdata").await? == script,
        "userdata edit lost the saved script"
    );
    h.absent(By::XPath(
        "//*[@role='dialog']//button[normalize-space(.)='+ Add boot file']",
    ))
    .await?;
    let updated = format!("{script}# edited from userdata\n");
    h.fill("boot-userdata", &updated).await?;
    h.modal_button("Save userdata").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let edited = h.api("/v1/vms").await?;
    anyhow::ensure!(
        edited[0]["spec"]["files"] == spec["files"] && edited[0]["spec"]["userdata"] == updated,
        "focused userdata edit changed boot files or lost script"
    );
    anyhow::ensure!(
        spec["files"][0]["mode"] == 384 && spec["files"][0]["uid"] == 1000,
        "boot owner and octal mode not preserved"
    );
    anyhow::ensure!(
        spec["environment"]["SERVICE_TOKEN"]["secret"] == "cloud-token"
            && spec["environment"]["REGION"] == "test-region",
        "environment sources not preserved"
    );
    anyhow::ensure!(
        spec["userdata"]
            .as_str()
            .unwrap_or_default()
            .contains("$REGION"),
        "userdata was not saved"
    );
    anyhow::ensure!(
        spec["files"][1]["content"] == "AP8B/g==" && spec["files"][1]["encoding"] == "base64",
        "binary upload did not preserve bytes"
    );
    h.button("Resolved configuration").await?;
    h.element(By::Css(
        "button[aria-label='Refresh resolved configuration']",
    ))
    .await?
    .click()
    .await?;
    let calls = h.element(By::Id("boot-launch-calls")).await?.text().await?;
    anyhow::ensure!(
        calls.contains("1. PUT /machine-config") && calls.contains("firemage.seed=1"),
        "resolved configuration did not list prepare calls"
    );
    h.element(By::Css("#boot-launch-calls .tok-key")).await?;
    h.element(By::Css("#boot-launch-command.syntax-view"))
        .await?;
    h.button("Seed Disk").await?;
    h.text("firemage/environment.sh").await?;
    h.screenshot("boot-launch-plan").await?;
    asset_source(h).await
}

// Userdata from an asset: the picker hides binaries, previews the script and saves only its ID.
async fn asset_source(h: &Harness) -> Result<()> {
    let upload = "/v1/assets?alias=agent-init&filename=agent-init.sh";
    let script = h
        .api_upload(upload, b"#!/bin/sh\necho from asset\n")
        .await?;
    let id = script["id"].as_str().context("asset id")?.to_owned();
    h.api_upload("/v1/assets?alias=disk-image&filename=disk.img", &[0, 1, 2])
        .await?;
    h.button("Userdata").await?;
    h.button("Edit userdata").await?;
    h.loaded().await?;
    h.radio("boot-userdata-source", "Asset").await?;
    h.click(By::Id("boot-userdata-asset")).await?;
    h.text("1 other hidden.").await?;
    h.click(By::XPath(
        "//*[@role='option'][.//*[normalize-space(.)='agent-init']]",
    ))
    .await?;
    let preview = h
        .element(By::Css("#boot-userdata-preview .tok-comment"))
        .await?;
    anyhow::ensure!(
        preview.text().await? == "#!/bin/sh",
        "userdata asset preview was not highlighted"
    );
    h.screenshot("boot-userdata-source").await?;
    h.modal_button("Save userdata").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let spec = &h.api("/v1/vms").await?[0]["spec"];
    anyhow::ensure!(
        spec["userdata_asset"] == id.as_str() && spec["userdata"].is_null(),
        "boot inputs did not switch userdata to the asset: {spec}"
    );
    h.element(By::XPath(
        "//*[@id='boot-userdata-script-head']//strong[normalize-space(.)='agent-init']",
    ))
    .await?;
    h.element(By::Css("#boot-userdata-script .tok-comment"))
        .await?;
    let edit = h.element(By::LinkText("Edit asset")).await?;
    anyhow::ensure!(
        edit.attr("href")
            .await?
            .is_some_and(|url| url.ends_with(&format!("#assets/{id}"))),
        "userdata asset has no direct editor link"
    );
    h.screenshot("boot-userdata-asset").await?;
    Ok(())
}
