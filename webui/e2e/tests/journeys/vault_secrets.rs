use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

/// Real catalog writes stay metadata-only, round-trip sources and fence concurrent edits.
pub async fn vault_secrets(h: &Harness) -> Result<()> {
    h.api_put(
        "/v1/secrets/vault-token",
        &json!({"value":"private-bootstrap-token"}),
        None,
    )
    .await?;
    h.login("admin").await?;
    h.navigate("Credentials").await?;
    h.tab("Credential providers").await?;
    h.button("Create credential provider").await?;
    h.fill("provider-name", "vault-browser").await?;
    h.select_value("provider-source", "stored").await?;
    h.select_value("provider-access", "vault-token").await?;
    h.select_value("provider-secret", "vault-token").await?;
    super::responsive_forms::check(h, "provider-aws-secrets").await?;
    h.select_value("provider-source", "metadata").await?;
    h.fill("provider-profile", "browser-profile").await?;
    super::responsive_forms::check(h, "provider-instance-profile").await?;
    h.select_value("provider-source", "vault").await?;
    h.fill("provider-vault-address", "https://vault.example.invalid")
        .await?;
    h.select_value("provider-vault-token", "vault-token")
        .await?;
    h.fill("provider-vault-namespace", "team").await?;
    h.fill("provider-vault-ttl", "0").await?;
    super::responsive_forms::check(h, "provider-vault-create").await?;
    h.modal_button("Save provider").await?;
    h.absent(By::Css("[role=dialog]")).await?;
    let providers = h.api("/v1/credential-providers").await?;
    let provider = providers
        .as_array()
        .context("provider list")?
        .iter()
        .find(|p| p["name"] == "vault-browser")
        .context("saved provider")?;
    let id = provider["id"].as_str().context("provider ID")?;
    ensure!(
        provider["source"]["connection"]["route"]["mode"] == "direct",
        "new Vault provider needs explicit Direct"
    );
    h.button("Edit provider").await?;
    ensure!(
        h.value("provider-vault-namespace").await? == "team",
        "namespace lost on edit"
    );
    ensure!(
        h.value("provider-vault-ttl").await? == "0",
        "zero TTL lost on edit"
    );
    super::responsive_forms::check(h, "provider-vault-edit").await?;
    h.modal_button("Cancel").await?;
    h.tab("Secrets").await?;
    h.button("Create secret").await?;
    h.click(By::Id("secret-multiline")).await?;
    h.fill("secret-value", "first\nsecond").await?;
    h.element(By::Css("textarea#secret-value")).await?;
    h.click(By::Id("secret-multiline")).await?;
    h.element(By::Css("input#secret-value[type=password]"))
        .await?;
    h.click(By::Id("secret-multiline")).await?;
    ensure!(
        h.value("secret-value").await? == "first\nsecond",
        "switching value format discarded the draft"
    );
    super::responsive_forms::check(h, "secret-multiline").await?;
    h.screenshot("secret-multiline-value").await?;
    h.fill("secret-name", "vault-browser-secret").await?;
    h.select_value("secret-source", "vault").await?;
    ensure!(
        h.value("secret-engine").await? == "v2",
        "new Vault secret must display its KV v2 default"
    );
    h.select_value("secret-provider", id).await?;
    h.fill("secret-mount", "secret").await?;
    h.fill("secret-path", "application/test").await?;
    h.fill("secret-field", "token").await?;
    h.fill("secret-version", "7").await?;
    super::responsive_forms::check(h, "secret-vault-create").await?;
    h.modal_button("Save secret").await?;
    h.absent(By::Css("[role=dialog]")).await?;
    h.text("Configured").await?;
    h.button("Check").await?;
    h.text("Secret resolution failed; verify provider access and dependencies")
        .await?;
    h.button("Refresh").await?;
    h.wait_js("String(Array.from(document.querySelectorAll('.mount-detail button')).filter(b => b.textContent.trim()==='Refresh').every(b => !b.disabled))", "true").await?;
    h.button("Edit secret").await?;
    ensure!(
        h.value("secret-source").await? == "vault"
            && h.value("secret-provider").await? == id
            && h.value("secret-engine").await? == "v2",
        "editing must display saved Vault source, provider and engine"
    );
    ensure!(
        h.value("secret-version").await? == "7",
        "KV version lost on edit"
    );
    super::responsive_forms::check(h, "secret-vault-edit").await?;
    h.select_value("secret-engine", "v1").await?;
    h.absent(By::Id("secret-version")).await?;
    h.modal_button("Save secret").await?;
    h.absent(By::Css("[role=dialog]")).await?;
    let rows = h.api("/v1/secrets").await?;
    let row = rows
        .as_array()
        .context("Secret list")?
        .iter()
        .find(|r| r["name"] == "vault-browser-secret")
        .context("Secret row")?;
    ensure!(
        row["source"]["engine"] == "v1" && row["source"].get("version").is_none(),
        "KV v1 retained hidden version"
    );
    ensure!(
        !rows.to_string().contains("private-bootstrap-token"),
        "listing exposed a value"
    );
    h.button("Edit secret").await?;
    h.select_value("secret-source", "stored").await?;
    h.fill("secret-value", "my-local-draft").await?;
    h.api_put(
        "/v1/secrets/vault-browser-secret",
        &json!({"value":"concurrent-value"}),
        None,
    )
    .await?;
    h.driver
        .execute(
            "document.querySelector('button[aria-label=\"Refresh credentials\"]').click()",
            vec![],
        )
        .await?;
    h.modal_button("Save secret").await?;
    h.text("catalog revision changed; reload before saving")
        .await?;
    ensure!(
        h.value("secret-value").await? == "my-local-draft",
        "conflict discarded draft"
    );
    super::responsive_forms::check(h, "secret-conflict").await?;
    h.screenshot("vault-source-conflict").await?;
    h.modal_button("Cancel").await?;
    h.button("Edit secret").await?;
    h.fill("secret-value", "final-value").await?;
    h.modal_button("Save secret").await?;
    h.absent(By::Css("[role=dialog]")).await?;
    let rows = h.api("/v1/secrets").await?;
    let row = rows
        .as_array()
        .context("Secret list")?
        .iter()
        .find(|r| r["name"] == "vault-browser-secret")
        .context("Secret row")?;
    ensure!(
        row["source"] == json!({"kind":"stored"}),
        "stored replacement retained Vault metadata"
    );
    Ok(())
}
