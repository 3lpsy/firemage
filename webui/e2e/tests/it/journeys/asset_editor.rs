use crate::support::Harness;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

const SCRIPT: &str = "#!/bin/sh\necho one\n";

async fn server_text(h: &Harness, id: &str) -> Result<Value> {
    h.api(&format!("/v1/assets/{id}/text")).await
}

// Saves the asset through the API against its current sha256, as another administrator would.
async fn change_elsewhere(h: &Harness, id: &str, content: &str) -> Result<()> {
    let current = server_text(h, id).await?;
    let sha256 = current["asset"]["sha256"]
        .as_str()
        .context("asset sha256")?;
    let path = format!("/v1/assets/{id}/text");
    h.api_put(&path, &json!({ "content": content }), Some(sha256))
        .await?;
    Ok(())
}

// The Unsaved mark clears when the save response lands.
async fn saved(h: &Harness) -> Result<()> {
    h.absent(By::Css(".asset-dirty")).await
}

async fn route_path(h: &Harness) -> Result<String> {
    Ok(h.driver
        .current_url()
        .await?
        .path()
        .trim_start_matches('/')
        .to_owned())
}

pub async fn asset_editor(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let upload = "/v1/assets?alias=agent-init&filename=agent-init.sh";
    let script = h.api_upload(upload, SCRIPT.as_bytes()).await?;
    let id = script["id"].as_str().context("asset id")?.to_owned();
    let upload = "/v1/assets?alias=overlay&filename=overlay.bin";
    let binary = h.api_upload(upload, &[0, 159, 146, 150]).await?;
    let binary_id = binary["id"].as_str().context("binary id")?.to_owned();
    h.client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(
            &json!({"name":"init-user","kernel":{"kind":"kernel","name":"vmlinux"},
            "rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":1024,"connection":{"route":{"mode":"direct"}}},"userdata_asset":id,
            "attachments":[{"asset_id":id,"destination":"/etc/agent/init.sh"}]}),
        )
        .send()
        .await?
        .error_for_status()?;

    // Edit appears only for likely text and opens the asset's page.
    h.navigate("Assets").await?;
    h.element(By::XPath("//tr[.//*[normalize-space(.)='overlay']]"))
        .await?;
    h.absent(By::XPath(
        "//tr[.//*[normalize-space(.)='overlay']]//button[normalize-space(.)='Edit']",
    ))
    .await?;
    h.row_button("agent-init", "Edit").await?;
    h.wait_filled("asset-text").await?;
    ensure!(
        route_path(h).await? == format!("assets/{id}"),
        "Edit did not open /assets/{{id}}"
    );
    ensure!(
        h.value("asset-text").await? == SCRIPT,
        "editor did not load the asset text"
    );
    let painted = h
        .element(By::Css(".asset-page .syntax-paint .tok-comment"))
        .await?;
    ensure!(
        painted.text().await? == "#!/bin/sh",
        "asset text was not highlighted"
    );
    h.text("1 VM (1 userdata)").await?;
    h.click(By::Css("#asset-usage summary")).await?;
    h.element(By::XPath(
        "//details[@id='asset-usage']//tr[.//a[normalize-space(.)='init-user']][./td[normalize-space(.)='Userdata']]",
    ))
    .await?;
    h.text("/etc/agent/init.sh").await?;
    let save = By::XPath("//button[normalize-space(.)='Save']");
    ensure!(
        !h.visible_element(save.clone()).await?.is_enabled().await?,
        "Save is enabled while clean"
    );

    // Typing marks the draft; Ctrl+S saves it and the paint never parses HTML.
    let edited = "#!/bin/sh\necho two <img src=x onerror=alert(1)>\n";
    h.fill("asset-text", edited).await?;
    h.element(By::Css(".asset-dirty")).await?;
    h.element(By::Css(".asset-page .syntax-changed")).await?;
    let parsed = h.driver.execute(
        "return document.querySelectorAll('.asset-page .syntax-paint img, .asset-page .syntax-paint script').length",
        vec![],
    ).await?;
    ensure!(parsed.json() == &json!(0), "asset text was parsed as HTML");
    h.screenshot("asset-editor").await?;
    h.element(By::Id("asset-text"))
        .await?
        .send_keys(Key::Control + "s")
        .await?;
    saved(h).await?;
    ensure!(
        server_text(h, &id).await?["text"]["content"] == edited,
        "Ctrl+S did not save"
    );

    // A save against an older version keeps the draft and the newer text until a confirmed Reload.
    change_elsewhere(h, &id, "#!/bin/sh\necho from api\n").await?;
    h.fill("asset-text", "#!/bin/sh\necho three\n").await?;
    h.click(save.clone()).await?;
    h.element(By::Css(".asset-conflict")).await?;
    ensure!(
        h.value("asset-text").await? == "#!/bin/sh\necho three\n",
        "conflict discarded the draft"
    );
    ensure!(
        server_text(h, &id).await?["text"]["content"] == "#!/bin/sh\necho from api\n",
        "a stale save replaced the newer version"
    );
    h.screenshot("asset-editor-conflict").await?;
    h.button("Reload").await?;
    h.text("Discard your draft?").await?;
    ensure!(
        h.value("asset-text").await? == "#!/bin/sh\necho three\n",
        "Reload discarded the draft before the confirm"
    );
    h.modal_button("Reload").await?;
    h.absent(By::Css(".asset-conflict")).await?;
    ensure!(
        h.value("asset-text").await? == "#!/bin/sh\necho from api\n",
        "Reload kept the stale draft"
    );

    // Overwrite confirms, then saves the draft over the newer version.
    change_elsewhere(h, &id, "#!/bin/sh\necho api again\n").await?;
    h.fill("asset-text", "#!/bin/sh\necho mine\n").await?;
    h.click(save.clone()).await?;
    h.element(By::Css(".asset-conflict")).await?;
    h.button("Overwrite").await?;
    h.text("Overwrite the newer version?").await?;
    h.modal_button("Overwrite").await?;
    h.absent(By::Css(".asset-conflict")).await?;
    saved(h).await?;
    ensure!(
        server_text(h, &id).await?["text"]["content"] == "#!/bin/sh\necho mine\n",
        "Overwrite did not save the draft"
    );

    // Line endings are a saved choice.
    h.select_value("asset-line-endings", "crlf").await?;
    h.element(By::Css(".asset-dirty")).await?;
    h.click(save).await?;
    saved(h).await?;
    ensure!(
        server_text(h, &id).await?["text"]["line_endings"] == "crlf",
        "CRLF was not saved"
    );

    // Leaving with unsaved edits asks first; Cancel keeps the draft and the page.
    h.fill("asset-text", "#!/bin/sh\necho unsaved\n").await?;
    h.click(By::XPath(
        "//aside[contains(@class,'sidebar')]//button[contains(normalize-space(.),'Virtual machines')]",
    ))
    .await?;
    h.text("Discard unsaved changes?").await?;
    h.modal_button("Cancel").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    ensure!(
        h.value("asset-text").await? == "#!/bin/sh\necho unsaved\n",
        "Cancel lost the draft"
    );
    ensure!(
        route_path(h).await? == format!("assets/{id}"),
        "Cancel left the asset page"
    );
    h.click(By::Css("a.back-link")).await?;
    h.text("Discard unsaved changes?").await?;
    h.modal_button("Discard changes").await?;
    h.element(By::Id("asset-search")).await?;
    ensure!(
        route_path(h).await? == "assets",
        "Discard did not return to the library"
    );

    // Binary assets keep download and replace without an editor.
    h.driver
        .goto(format!("{}/assets/{binary_id}", h.url))
        .await?;
    h.element(By::Id("asset-not-text")).await?;
    h.text("Binary content.").await?;
    let download = h
        .element(By::XPath("//a[normalize-space(.)='Download']"))
        .await?;
    ensure!(
        download.attr("download").await?.as_deref() == Some("overlay.bin")
            && download
                .attr("href")
                .await?
                .is_some_and(|href| href.ends_with(&format!("/v1/assets/{binary_id}/content"))),
        "Download does not point at the asset content"
    );
    h.element(By::XPath("//button[normalize-space(.)='Replace file']"))
        .await?;
    h.absent(By::XPath("//button[normalize-space(.)='Save']"))
        .await?;
    h.screenshot("asset-editor-binary").await?;
    Ok(())
}
