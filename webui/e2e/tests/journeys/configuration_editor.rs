use anyhow::{Result, ensure};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn editor(h: &Harness) -> Result<()> {
    h.element(By::Id("config-session_ttl")).await?;
    ensure!(
        h.value("config-oidc-owner").await?
            == h.api("/v1/me").await?["id"].as_str().unwrap_or_default(),
        "new OIDC proxy routes must select the current administrator"
    );
    ensure!(
        h.value("config-oidc-route").await? == "direct",
        "omitted OIDC setting must display the server's Direct route"
    );
    h.click(By::XPath("//summary[normalize-space(.)='Listener']"))
        .await?;
    ensure!(
        !h.visible_element(By::Id("config-listen"))
            .await?
            .is_enabled()
            .await?,
        "locked listener editable"
    );
    h.click(By::XPath("//summary[normalize-space(.)='Listener']"))
        .await?;
    h.click(By::XPath("//summary[normalize-space(.)='Updater']"))
        .await?;
    ensure!(
        h.value("updater-enabled").await? == "true",
        "updater default must display Enabled"
    );
    ensure!(
        h.value("config-updater-route").await? == "direct",
        "updater default route must display Direct"
    );
    ensure!(
        h.value("updater-manifest_url")
            .await?
            .contains("/3lpsy/firemage/releases/latest/download/update.json"),
        "updater source default missing"
    );
    h.text("Set in the host file. The API cannot change the signing key.")
        .await?;
    super::responsive_forms::check(h, "configuration-updater").await?;
    h.click(By::XPath("//summary[normalize-space(.)='Updater']"))
        .await?;
    h.fill("config-session_ttl", "900").await?;
    super::responsive_forms::check(h, "configuration-fields").await?;
    h.button("Server TOML").await?;
    let changed = h.value("server-toml").await?;
    ensure!(
        changed.contains("session_ttl = 900"),
        "form change absent from TOML"
    );
    super::responsive_forms::check(h, "configuration-toml").await?;
    h.fill("server-toml", "[server\n").await?;
    ensure!(
        h.driver
            .execute(
                "return !window.dispatchEvent(new Event('beforeunload', {cancelable:true}))",
                vec![]
            )
            .await?
            .json()
            == &serde_json::json!(true),
        "dirty configuration did not guard document unload"
    );
    h.click(By::XPath("//aside[contains(@class,'sidebar')]//button[contains(normalize-space(.),'Virtual machines')]" )).await?;
    h.text("Discard unsaved changes?").await?;
    h.modal_button("Cancel").await?;
    ensure!(
        h.value("server-toml").await? == "[server\n",
        "navigation discarded invalid TOML"
    );
    h.button("Editor").await?;
    h.text("The draft contains invalid TOML").await?;
    h.button("Server TOML").await?;
    ensure!(
        h.value("server-toml").await? == "[server\n",
        "invalid TOML replaced on tab switch"
    );
    h.fill("server-toml", &changed).await?;
    h.button("Editor").await?;
    h.fill("config-session_ttl", "18446744073709551616").await?;
    h.text("Enter a whole number").await?;
    ensure!(
        !h.visible_element(By::XPath(
            "//button[normalize-space(.)='Validate & review']"
        ))
        .await?
        .is_enabled()
        .await?,
        "invalid number allowed validation"
    );
    h.button("Server TOML").await?;
    ensure!(
        h.value("server-toml")
            .await?
            .contains("18446744073709551616"),
        "invalid number disappeared"
    );
    h.button("Editor").await?;
    h.fill("config-session_ttl", "600").await?;
    h.select_value("config-oidc_client_secret", "set").await?;
    h.fill("config-oidc-secret-value", "first\nsecond").await?;
    h.button("Server TOML").await?;
    let draft: toml::Value = toml::from_str(&h.value("server-toml").await?)?;
    ensure!(
        draft["server"]["oidc_client_secret"].as_str() == Some("first\nsecond"),
        "multiline secret draft changed"
    );
    h.button("Editor").await?;
    h.select_value("config-oidc_client_secret", "clear").await?;
    h.button("Server TOML").await?;
    let draft: toml::Value = toml::from_str(&h.value("server-toml").await?)?;
    ensure!(
        draft["server"].get("oidc_client_secret").is_none(),
        "Clear retained secret"
    );
    h.button("Editor").await?;
    h.select_value("config-oidc_client_secret", "keep").await?;
    h.screenshot("configuration-editor").await?;
    h.button("Server TOML").await?;
    Ok(())
}
