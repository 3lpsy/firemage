use crate::support::Harness;
use anyhow::Result;
use thirtyfour::prelude::*;

const ACTIVE_TAB: &str =
    "document.querySelector('.catalog-page .tabs .active')?.firstChild?.textContent?.trim()";
const DRAWER_TITLE: &str = "document.querySelector('.mount-detail h2')?.textContent";

/// Secrets and Credential providers tabs: default route, counts, drawer deep links, a stale
/// delete and the secret-to-provider reference. Expects mount-access/mount-secret and one provider.
pub async fn secrets_tabs(h: &Harness, provider: &str) -> Result<()> {
    h.navigate("Virtual machines").await?;
    h.navigate("Credentials").await?;
    h.tab("Secrets").await?;
    h.wait_js("location.pathname", "/credentials/secrets")
        .await?;
    h.wait_js(ACTIVE_TAB, "Secrets").await?;

    goto(h, &format!("secrets/providers/{provider}")).await?;
    h.wait_js(ACTIVE_TAB, "Credential providers").await?;
    h.wait_js(DRAWER_TITLE, "object-credentials").await?;
    h.screenshot("credential-providers-tab").await?;

    stale_delete(h).await?;

    goto(h, "secrets/secrets/mount-access").await?;
    h.text("Credential providers (1)").await?;
    h.screenshot("secrets-tab").await?;
    h.click(By::XPath(
        "//aside[contains(@class,'mount-detail')]//a[normalize-space()='object-credentials']",
    ))
    .await?;
    h.wait_js(
        "location.pathname",
        &format!("/credentials/providers/{provider}"),
    )
    .await?;
    h.wait_js(DRAWER_TITLE, "object-credentials").await?;
    h.click(By::Css(
        "button[aria-label='Close credential provider details']",
    ))
    .await?;
    h.wait_js("location.pathname", "/credentials/providers")
        .await?;
    h.absent(By::Css(".mount-detail")).await
}

// Deleting a secret removed elsewhere refetches the list and reports it missing.
async fn stale_delete(h: &Harness) -> Result<()> {
    let path = format!("{}/v1/secrets/stale-secret", h.url);
    h.client
        .put(&path)
        .bearer_auth(&h.token)
        .json(&serde_json::json!({"value": "stale-private-value"}))
        .send()
        .await?
        .error_for_status()?;
    goto(h, "secrets/secrets/stale-secret").await?;
    h.button("Delete secret").await?;
    h.client
        .delete(&path)
        .bearer_auth(&h.token)
        .send()
        .await?
        .error_for_status()?;
    h.modal_button("Delete secret").await?;
    h.text("Secret not found.").await?;
    h.absent(By::LinkText("stale-secret")).await
}

async fn goto(h: &Harness, path: &str) -> Result<()> {
    h.driver.goto(format!("{}/{path}", h.url)).await?;
    Ok(())
}
