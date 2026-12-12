use crate::support::Harness;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn create(h: &Harness) -> Result<()> {
    h.element(By::Css(".mount-editor")).await?;
    h.absent(By::Css("[role='dialog']")).await?;
    anyhow::ensure!(
        h.driver.current_url().await?.path() == "/mounts/new",
        "mount creation did not navigate to its page"
    );
    h.driver.refresh().await?;
    h.element(By::Id("mount-name")).await?;
    h.element(By::Css(".mount-editor .form-index")).await?;
    h.element(By::Css("#mount-section-source[open]")).await?;
    h.button("Resource limits").await?;
    h.element(By::Css("#mount-section-limits[open]")).await?;
    h.button("Source").await?;
    super::responsive_forms::check(h, "mount-create").await?;
    h.screenshot("mount-create-page").await?;
    h.driver.back().await?;
    h.absent(By::Css(".mount-editor")).await?;
    h.driver.forward().await?;
    h.element(By::Id("mount-name")).await?;
    pattern_tabs(h).await?;
    Ok(())
}

pub async fn edit(h: &Harness, id: &str, local: &Value) -> Result<()> {
    h.element(By::Css(".mount-editor")).await?;
    h.absent(By::Css("[role='dialog']")).await?;
    anyhow::ensure!(
        h.driver.current_url().await?.path() == format!("/mounts/{id}/edit"),
        "mount editing did not navigate to its page"
    );
    h.driver.refresh().await?;
    h.element(By::Id("mount-name")).await?;
    anyhow::ensure!(
        h.value("mount-name").await? == "shared-files",
        "reload lost the mount edit route"
    );
    super::responsive_forms::check(h, "mount-edit").await?;
    h.screenshot("mount-edit-page").await?;
    switch_mounts(h, id, local).await
}

async fn switch_mounts(h: &Harness, remote_id: &str, local: &Value) -> Result<()> {
    let local_id = local["id"].as_str().context("local mount ID")?;
    let mut update = super::mounts::definition_update(local);
    update["include"] = json!(["docs/**"]);
    update["ignore"] = json!(["local-only/"]);
    h.client
        .put(format!("{}/v1/mounts/{local_id}", h.url))
        .bearer_auth(&h.token)
        .json(&update)
        .send()
        .await?
        .error_for_status()?;
    let revised = h.api(&format!("/v1/mounts/{local_id}")).await?;
    let revision = revised["revision"].as_u64().context("local revision")?;
    anyhow::ensure!(
        revised["revision"] != local["revision"],
        "fixture did not advance the local mount revision"
    );
    h.fill("mount-name", "unsaved-remote-draft").await?;
    h.fill("mount-include", "unsaved/**").await?;
    h.button("Exclude").await?;
    h.fill("mount-ignore", "unsaved/").await?;
    h.driver
        .execute(
            "window.mountEditorNavigation = true; history.pushState(null, '', '/' + arguments[0]); window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!("mounts/{local_id}/edit"))],
        )
        .await?;
    h.text("Discard unsaved changes?").await?;
    h.modal_button("Cancel").await?;
    anyhow::ensure!(
        h.value("mount-name").await? == "unsaved-remote-draft",
        "cancel lost mount draft"
    );
    h.driver
        .execute(
            "history.pushState(null, '', '/' + arguments[0]); window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!("mounts/{local_id}/edit"))],
        )
        .await?;
    h.text("Discard unsaved changes?").await?;
    h.modal_button("Discard changes").await?;
    h.text("local-files").await?;
    anyhow::ensure!(
        h.value("mount-include").await? == "docs/**",
        "switching mount reused include draft"
    );
    h.fill("mount-include", "").await?;
    h.button("Exclude").await?;
    anyhow::ensure!(
        h.value("mount-name").await? == "local-files"
            && h.value("mount-source").await? == "local"
            && h.value("mount-host-directory").await? == h.mount_directory()
            && h.value("mount-ignore").await? == "local-only/",
        "switching edit routes reused another mount's source or unsaved draft"
    );
    anyhow::ensure!(
        h.driver
            .execute("return window.mountEditorNavigation === true", vec![])
            .await?
            .json()
            == &json!(true),
        "switching edit routes reloaded the document"
    );
    h.fill(
        "mount-ignore",
        "local-saved/\nios/build\n!ios/build/device-testing.zip",
    )
    .await?;
    h.button("Save mount").await?;
    h.absent(By::Css(".mount-editor")).await?;
    let saved = h.api(&format!("/v1/mounts/{local_id}")).await?;
    anyhow::ensure!(
        saved["revision"]
            .as_u64()
            .is_some_and(|value| value > revision)
            && saved["ignore"]
                == json!(["local-saved/", "ios/build", "!ios/build/device-testing.zip"]),
        "mount edit route saved with a stale revision or to the wrong mount"
    );
    anyhow::ensure!(
        saved["include"] == json!([]),
        "empty include was replaced by include-all"
    );
    h.driver
        .execute(
            "history.pushState(null, '', '/' + arguments[0]); window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!("mounts/{remote_id}/edit"))],
        )
        .await?;
    h.text("shared-files").await?;
    anyhow::ensure!(
        h.value("mount-include").await? == "src/**\nREADME.md",
        "returning to mount lost saved include patterns"
    );
    h.button("Exclude").await?;
    anyhow::ensure!(
        h.value("mount-name").await? == "shared-files"
            && h.value("mount-source").await? == "remote"
            && h.value("mount-endpoint-name").await? == "browser-client"
            && h.value("mount-ignore").await? == "target/\n*.tmp",
        "returning to the original mount leaked another edit draft"
    );
    Ok(())
}

async fn pattern_tabs(h: &Harness) -> Result<()> {
    anyhow::ensure!(h.value("mount-include").await? == "**");
    let height = h
        .driver
        .execute(
            "return document.getElementById('mount-include').getBoundingClientRect().height",
            vec![],
        )
        .await?
        .json()
        .as_f64()
        .context("include height")?;
    h.button("Exclude").await?;
    anyhow::ensure!(
        !h.value("mount-ignore").await?.is_empty(),
        "existing default exclusions were lost"
    );
    let excluded_height = h
        .driver
        .execute(
            "return document.getElementById('mount-ignore').getBoundingClientRect().height",
            vec![],
        )
        .await?
        .json()
        .as_f64()
        .context("exclude height")?;
    anyhow::ensure!(
        (height - excluded_height).abs() <= 1.0,
        "switching pattern tabs changed textarea height"
    );
    h.text("Exclude rules run in order; the last match wins.")
        .await?;
    h.button("Include").await?;
    Ok(())
}

// Members get the notice on every create/edit page, before an edit loader's 404.
pub async fn read_only(h: &Harness, id: &str) -> Result<()> {
    let pages = [
        ("mounts/new".to_owned(), "a mount", ".mount-editor"),
        (format!("mounts/{id}/edit"), "a mount", ".mount-editor"),
        ("services/new".into(), "a service map", ".service-editor"),
        (
            "services/missing/edit".into(),
            "a service map",
            ".service-editor",
        ),
        (
            "egress/proxies/new".into(),
            "an upstream proxy",
            ".proxy-editor-page",
        ),
        (
            "egress/proxies/missing/edit".into(),
            "an upstream proxy",
            ".proxy-editor-page",
        ),
    ];
    for (path, resource, page) in pages {
        h.driver.goto(format!("{}/{path}", h.url)).await?;
        h.text(&format!(
            "Administrator access is required to create or edit {resource}."
        ))
        .await?;
        h.absent(By::Css(page)).await?;
    }
    h.navigate("Mounts").await
}
