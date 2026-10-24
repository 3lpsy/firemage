use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn asset_replacement_reload(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let asset = h
        .api_upload(
            "/v1/assets?alias=reload-script&filename=reload.sh",
            b"#!/bin/sh\necho original\n",
        )
        .await?;
    let id = asset["id"].as_str().context("asset id")?;
    h.driver.goto(format!("{}/#assets/{id}", h.url)).await?;
    h.wait_filled("asset-text").await?;
    h.driver
        .execute(
            r#"
            const original = window.fetch.bind(window), path = arguments[0];
            window.fetch = async (input, init = {}) => {
                const url = new URL(typeof input === 'string' ? input : input.url, location.href);
                const response = await original(input, init);
                if (url.pathname === path && (init.method || input.method || 'GET') === 'GET') {
                    return new Promise(resolve => {
                        window.finishAssetReload = () => {
                            window.fetch = original;
                            delete window.finishAssetReload;
                            resolve(response);
                        };
                    });
                }
                return response;
            };
            "#,
            vec![json!(format!("/v1/assets/{id}/text"))],
        )
        .await?;
    h.button("Replace file").await?;
    let replacement = tempfile::Builder::new().suffix(".sh").tempfile()?;
    let content = "#!/bin/sh\necho replacement\n";
    std::fs::write(replacement.path(), content)?;
    h.element(By::Id("asset-replace-file"))
        .await?
        .send_keys(replacement.path().to_string_lossy().as_ref())
        .await?;
    h.modal_button("Replace file").await?;
    h.wait_js("typeof window.finishAssetReload", "function")
        .await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.absent(By::Id("asset-text")).await?;
    h.text("Loading asset").await?;
    h.driver
        .execute("window.finishAssetReload()", vec![])
        .await?;
    h.wait_filled("asset-text").await?;
    ensure!(h.value("asset-text").await? == content);
    let draft = "#!/bin/sh\necho new draft\n";
    h.fill("asset-text", draft).await?;
    h.button("Save").await?;
    h.absent(By::Css(".asset-dirty")).await?;
    ensure!(h.api(&format!("/v1/assets/{id}/text")).await?["text"]["content"] == draft);
    Ok(())
}
