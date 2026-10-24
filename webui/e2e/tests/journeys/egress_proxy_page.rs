use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

async fn fragment(h: &Harness) -> Result<String> {
    Ok(h.driver
        .current_url()
        .await?
        .fragment()
        .unwrap_or_default()
        .to_owned())
}

/// A row's + opens the proxy page in place of the policy draft, without a dialog.
pub async fn from_policy(h: &Harness, row: &str) -> Result<()> {
    h.element(By::XPath(format!(
        "//*[@id='{row}']/ancestor::*[contains(@class,'egress-connection-fields')][1]//button[normalize-space()='Create proxy']"
    )))
    .await?
    .click()
    .await?;
    h.element(By::Css(".proxy-editor-page")).await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.element(By::XPath(
        "//*[contains(@class,'proxy-editor-page')]//a[normalize-space(.)='Back to policy draft']",
    ))
    .await?;
    h.wait_js("document.activeElement?.id", "proxy-alias").await
}

/// Creating returns to the policy draft with focus on the row's selector.
pub async fn create_from_policy(h: &Harness, row: &str) -> Result<()> {
    h.button("Create proxy").await?;
    h.absent(By::Css(".proxy-editor-page")).await?;
    h.element(By::Css(".egress-editor-page")).await?;
    h.wait_js("document.activeElement?.id", row).await
}

/// The catalog's create action is an addressable page; Cancel and Create return to the catalog.
pub async fn catalog_create(h: &Harness) -> Result<()> {
    h.tab("Upstream proxies").await?;
    h.button("Create upstream proxy").await?;
    h.element(By::Css(".proxy-editor-page")).await?;
    h.absent(By::Css("[role='dialog']")).await?;
    ensure!(
        fragment(h).await? == "egress/proxies/new",
        "proxy creation is not addressable"
    );
    h.driver.refresh().await?;
    h.element(By::Id("proxy-alias")).await?;
    h.button("Proxy TLS").await?;
    h.element(By::Css("#proxy-section-tls[open]")).await?;
    super::responsive_forms::check(h, "proxy-create").await?;
    h.screenshot("proxy-create-page").await?;
    h.button("Cancel").await?;
    h.absent(By::Css(".proxy-editor-page")).await?;
    ensure!(
        fragment(h).await? == "egress/proxies",
        "cancel did not return to the proxy catalog"
    );
    h.button("Create upstream proxy").await?;
    h.fill("proxy-alias", "catalog-exit").await?;
    h.fill("proxy-url", "http://catalog.example.com:3128")
        .await?;
    h.button("Create proxy").await?;
    h.absent(By::Css(".proxy-editor-page")).await?;
    h.element(By::Css(".catalog-drawer")).await?;
    let proxies = h.api("/v1/egress/proxies").await?;
    let id = proxies
        .as_array()
        .context("proxy catalog")?
        .iter()
        .find(|proxy| proxy["alias"] == "catalog-exit")
        .and_then(|proxy| proxy["id"].as_str())
        .context("created proxy")?;
    ensure!(
        fragment(h).await? == format!("egress/proxies/{id}"),
        "creating a proxy did not open its inspector"
    );
    Ok(())
}

/// The drawer's Edit opens an addressable page that survives a reload and saves back to the drawer.
pub async fn edit(h: &Harness, id: &str) -> Result<()> {
    h.tab("Upstream proxies").await?;
    h.click(By::LinkText("shared-exit")).await?;
    h.button("Edit proxy").await?;
    h.element(By::Css(".proxy-editor-page")).await?;
    ensure!(
        fragment(h).await? == format!("egress/proxies/{id}/edit"),
        "proxy editing is not addressable"
    );
    h.driver.refresh().await?;
    h.fill("proxy-url", "socks5://proxy.example.com:1080")
        .await?;
    super::responsive_forms::check(h, "proxy-edit").await?;
    h.screenshot("proxy-edit-page").await?;
    h.button("Save proxy").await?;
    h.absent(By::Css(".proxy-editor-page")).await?;
    h.element(By::Css(".catalog-drawer")).await?;
    ensure!(
        fragment(h).await? == format!("egress/proxies/{id}"),
        "saving did not return to the proxy inspector"
    );
    let proxy = h.api(&format!("/v1/egress/proxies/{id}")).await?;
    ensure!(
        proxy["proxy"]["url"] == "socks5://proxy.example.com:1080",
        "SOCKS5 proxy was not saved"
    );
    Ok(())
}

/// Closing a child draft preserves the dirty policy's navigation protection.
pub async fn nested_drafts(h: &Harness, row: &str) -> Result<()> {
    h.fill("proxy-alias", "unsaved-proxy").await?;
    let back = By::XPath(
        "//*[contains(@class,'proxy-editor-page')]//a[normalize-space(.)='Back to policy draft']",
    );
    h.click(back.clone()).await?;
    h.text("Discard unsaved changes?").await?;
    h.modal_button("Cancel").await?;
    ensure!(
        h.value("proxy-alias").await? == "unsaved-proxy",
        "cancel lost child draft"
    );
    h.click(back).await?;
    h.modal_button("Discard changes").await?;
    h.absent(By::Css(".proxy-editor-page")).await?;
    h.click(By::XPath("//aside[contains(@class,'sidebar')]//button[contains(normalize-space(.),'Virtual machines')]" )).await?;
    h.text("Discard unsaved changes?").await?;
    h.modal_button("Cancel").await?;
    ensure!(
        h.value("policy-alias").await? == "shared-review",
        "child close lost parent draft"
    );
    from_policy(h, row).await
}
