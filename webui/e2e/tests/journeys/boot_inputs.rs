use anyhow::Result;
use firemage_webui_e2e::Harness;
use std::io::Write;
use thirtyfour::prelude::*;

pub async fn boot_inputs(h: &Harness) -> Result<()> {
    super::environment::variables(h).await?;
    h.button("Boot").await?;
    h.button("Configure boot inputs").await?;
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
    h.element(By::Id("boot-1-upload"))
        .await?
        .send_keys(upload.path().to_string_lossy().as_ref())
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
    super::clipboard::copy(h, "Copy userdata script", script).await?;
    let painted = h
        .element(By::Css("#boot-userdata-script .shell-comment"))
        .await?;
    anyhow::ensure!(
        painted.text().await? == "#!/bin/sh",
        "saved userdata was not highlighted"
    );
    h.screenshot("boot-userdata-script").await?;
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
    h.text("firemage/environment.sh").await?;
    h.screenshot("boot-launch-plan").await?;
    Ok(())
}
