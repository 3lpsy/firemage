use anyhow::Result;
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn recovery(h: &Harness, raw_edits: bool) -> Result<()> {
    workload(h).await?;
    let command = h.value("vm-workload-command").await?;
    h.fill("vm-workload-command", "asdfasdf").await?;
    h.button("Full TOML").await?;
    h.text("expected a sequence").await?;
    h.button("Guided setup").await?;
    workload(h).await?;
    anyhow::ensure!(
        h.value("vm-workload-command").await? == "asdfasdf",
        "returning from invalid generated TOML replaced the guided command"
    );
    h.fill("vm-workload-command", &command).await?;
    h.button("Full TOML").await?;
    h.absent(By::Css(".vm-editor-page [role='alert']")).await?;
    let valid = h.value("vm-toml").await?;
    if raw_edits {
        let invalid = format!("{valid}\n[");
        h.fill("vm-toml", &invalid).await?;
        h.element(By::Css(".vm-editor-page [role='alert']")).await?;
        h.button("Guided setup").await?;
        workload(h).await?;
        anyhow::ensure!(
            h.value("vm-workload-command").await? == command,
            "invalid raw TOML changed the guided draft"
        );
        anyhow::ensure!(
            !h.visible_element(By::Css(".form-actions button[type='submit']"))
                .await?
                .is_enabled()
                .await?,
            "save would silently discard pending TOML edits"
        );
        h.button("Full TOML").await?;
        anyhow::ensure!(
            h.value("vm-toml").await? == invalid,
            "switching tabs erased invalid raw TOML"
        );
        h.button("Guided setup").await?;
        h.screenshot("vm-form-invalid-toml-recovery").await?;
        h.button("Use guided draft").await?;
        h.button("Full TOML").await?;
        anyhow::ensure!(
            h.value("vm-toml").await? == valid,
            "using the guided draft did not replace the invalid raw TOML"
        );
    }
    h.button("Guided setup").await?;
    Ok(())
}

async fn workload(h: &Harness) -> Result<()> {
    let section = h
        .element(By::Css("button[aria-controls='vm-section-workload']"))
        .await?;
    if section.attr("aria-expanded").await?.as_deref() != Some("true") {
        section.click().await?;
    }
    h.element(By::Id("vm-workload-command")).await?;
    Ok(())
}
