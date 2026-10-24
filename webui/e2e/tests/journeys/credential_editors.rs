use anyhow::{Result, ensure};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn survives_refresh(h: &Harness) -> Result<()> {
    h.button("Rotate").await?;
    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), b"credential import browser fixture")?;
    h.element(By::Css("input[aria-label='Private key file']"))
        .await?
        .send_keys(file.path().to_string_lossy().as_ref())
        .await?;
    let password = h
        .element(By::Css("[role=dialog] input[type=password]"))
        .await?;
    password.send_keys("typed-passphrase").await?;
    super::responsive_forms::check(h, "credential-rotate").await?;
    h.driver.execute("window.__credentialFixture.holdDetails=true;window.__credentialFixture.identity.generation=2;document.querySelector('[aria-label=\"Refresh credentials\"]').click();", vec![]).await?;
    h.wait_js("String(window.__credentialFixture.details.length)", "1")
        .await?;
    assert_password(h).await?;
    h.driver.execute("window.__credentialFixture.holdDetails=false;window.__credentialFixture.details.shift()();", vec![]).await?;
    frames(h).await?;
    assert_password(h).await?;
    ensure!(
        h.driver
            .find(By::Css("[role=dialog] input[type=file]"))
            .await?
            .prop("value")
            .await?
            .is_some_and(|v| !v.is_empty()),
        "refresh discarded the imported file"
    );
    h.modal_button("Cancel").await?;

    h.button("Edit").await?;
    h.fill("credential-edit-description", "local draft").await?;
    super::responsive_forms::check(h, "credential-metadata").await?;
    h.driver.execute("window.__credentialFixture.identity.generation=3;document.querySelector('[aria-label=\"Refresh credentials\"]').click();", vec![]).await?;
    h.wait_js("String(window.__credentialFixture.requests.filter(r=>r.path==='/v1/identities/'+window.__credentialFixture.key && r.method==='GET').length >= 3)", "true").await?;
    frames(h).await?;
    ensure!(
        h.driver
            .find(By::Id("credential-edit-description"))
            .await?
            .prop("value")
            .await?
            .as_deref()
            == Some("local draft"),
        "refresh replaced draft text"
    );
    h.modal_button("Save").await?;
    h.text("Credential changed; reload before editing.").await?;
    let edits = h
        .driver
        .execute("return window.__credentialFixture.edits", vec![])
        .await?;
    ensure!(
        edits.json()[0]["generation"] == 2,
        "editor submitted a refreshed generation with an old draft"
    );
    h.modal_button("Cancel").await?;
    Ok(())
}

async fn assert_password(h: &Harness) -> Result<()> {
    ensure!(
        h.driver
            .find(By::Css("[role=dialog] input[type=password]"))
            .await?
            .prop("value")
            .await?
            .as_deref()
            == Some("typed-passphrase"),
        "refresh discarded the passphrase"
    );
    Ok(())
}

async fn frames(h: &Harness) -> Result<()> {
    h.driver.execute_async("const done=arguments[arguments.length-1];requestAnimationFrame(()=>requestAnimationFrame(done));",vec![]).await?;
    Ok(())
}

// Exercise the remaining credential dialogs without publishing fixture material.
pub async fn certificate_and_unlock(h: &Harness) -> Result<()> {
    h.driver.execute("Object.assign(window.__credentialFixture.identity,{purpose:'ssh_auth'});window.__credentialFixture.identity.active.unlock_mode='manual';document.querySelector('[aria-label=\"Refresh credentials\"]').click()", vec![]).await?;
    h.button("Import certificate").await?;
    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), b"public certificate browser fixture")?;
    h.element(By::Css("input[aria-label='Public certificate file']"))
        .await?
        .send_keys(file.path().to_string_lossy().as_ref())
        .await?;
    h.fill("renew-passphrase", "fixture-passphrase").await?;
    super::responsive_forms::check(h, "credential-certificate").await?;
    h.click(By::Css("[role=dialog] button[aria-label='Close dialog']"))
        .await?;
    h.button("Unlock for a VM").await?;
    h.select_value("unlock-vm", "22222222-2222-4222-8222-222222222222")
        .await?;
    h.fill("unlock-passphrase", "fixture-passphrase").await?;
    super::responsive_forms::check(h, "credential-unlock").await?;
    h.click(By::Css("[role=dialog] button[aria-label='Close dialog']"))
        .await?;
    rotation_preserves_manual(h).await?;
    Ok(())
}

async fn rotation_preserves_manual(h: &Harness) -> Result<()> {
    h.button("Rotate").await?;
    let manual = h
        .element(By::XPath(
            "//*[@role='dialog']//label[contains(.,'Require manual unlock')]/input",
        ))
        .await?;
    ensure!(
        manual.is_selected().await?,
        "rotation discarded the saved manual mode"
    );
    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), b"encrypted replacement browser fixture")?;
    h.element(By::Css("input[aria-label='Private key file']"))
        .await?
        .send_keys(file.path().to_string_lossy().as_ref())
        .await?;
    h.element(By::Css("[role=dialog] input[type=password]"))
        .await?
        .send_keys("fixture-passphrase")
        .await?;
    h.modal_button("Rotate credential").await?;
    h.wait_js(
        "String(window.__credentialFixture.rotation?.material.unlock_mode)",
        "manual",
    )
    .await?;
    h.absent(By::Css("[role=dialog]")).await?;
    Ok(())
}
