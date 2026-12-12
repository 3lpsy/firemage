use crate::support::Harness;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn remote_assets(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let vm: Value = h
        .client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(
            &json!({"name":"asset-policies", "kernel":{"kind":"kernel","name":"vmlinux"},
            "rootfs":{"kind":"local","path":h.asset("rootfs.ext4")}}),
        )
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let id = vm["id"].as_str().context("VM id")?.to_owned();
    h.driver
        .execute(include_str!("remote_assets_fixture.js"), vec![vm])
        .await?;
    h.navigate("Assets").await?;
    h.row_button("remote-config", "Redownload").await?;
    h.wait_js("String(window.__remoteAssets.refreshes.length)", "1")
        .await?;
    h.driver
        .execute("window.__remoteAssets.failRefresh = true", vec![])
        .await?;
    h.row_button("app-repo", "Pull latest").await?;
    h.text("Fixture download failed; cached version retained")
        .await?;
    h.driver
        .execute("window.__remoteAssets.failRefresh = false", vec![])
        .await?;

    h.button("+ Add asset").await?;
    h.radio("asset-source", "Git repository").await?;
    h.fill("asset-alias", "imported-repo").await?;
    h.fill("asset-import-url", "https://example.com/team/app.git")
        .await?;
    h.select_value("asset-git-reference", "tag").await?;
    h.fill("asset-git-ref-name", "v1.2.3").await?;
    h.click(By::Id("asset-git-submodules")).await?;
    h.click(By::Id("asset-auth-basic")).await?;
    h.select_value("asset-auth-username", "repo-user").await?;
    h.select_value("asset-auth-password", "repo-token").await?;
    h.button("+ Add header").await?;
    h.fill("asset-header-name-0", "X-Access-Token").await?;
    h.select_value("asset-header-secret-0", "repo-token")
        .await?;
    let header_layout = h.driver.execute(r#"
        const rect=id=>document.getElementById(id).getBoundingClientRect();
        const name=rect('asset-header-name-0'),secret=rect('asset-header-secret-0');
        const prefix=rect('asset-header-prefix-0');
        const remove=document.querySelector('button[aria-label="Remove header 1"]').getBoundingClientRect();
        return Math.abs(name.top-secret.top)<2 && remove.height<=prefix.height+2
            && Math.abs(remove.bottom-prefix.bottom)<2;
    "#, vec![]).await?;
    ensure!(
        header_layout.json() == &json!(true),
        "header fields or action are misaligned"
    );
    super::responsive_forms::check(h, "git-asset-import").await?;
    h.screenshot("git-asset-import").await?;
    h.modal_button("Add asset").await?;
    h.absent(By::Id("asset-upload-section")).await?;
    h.text("imported-repo").await?;
    let writes = h
        .driver
        .execute("return window.__remoteAssets.writes", vec![])
        .await?;
    let created = &writes.json()[0]["body"];
    ensure!(created["git"]["reference"] == json!({"kind":"tag","name":"v1.2.3"}));
    ensure!(created["git"]["submodules"] == true);
    ensure!(created["auth"]["basic"]["password_secret"] == "repo-token");
    ensure!(created["auth"]["headers"]["x-access-token"]["secret"] == "repo-token");

    h.row_button("remote-config", "Configure").await?;
    h.click(By::Id("asset-auth-sigv4")).await?;
    h.fill("asset-auth-region", "us-east-1").await?;
    h.fill("asset-auth-service", "s3").await?;
    h.select_value("asset-auth-access-key", "aws-id").await?;
    h.select_value("asset-auth-secret-key", "aws-key").await?;
    h.modal_button("Save source").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let writes = h
        .driver
        .execute("return window.__remoteAssets.writes", vec![])
        .await?;
    ensure!(
        writes.json()[1]["body"]["url"].is_null(),
        "redacted URL replaced the complete saved URL"
    );
    ensure!(writes.json()[1]["body"]["auth"]["sigv4"]["secret_key_secret"] == "aws-key");

    h.row_button("app-repo", "Configure").await?;
    h.click(By::Id("asset-reset-host-key")).await?;
    h.select_value("asset-host-key-mode", "ignore").await?;
    h.absent(By::Id("asset-reset-host-key")).await?;
    h.modal_button("Save source").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let writes = h
        .driver
        .execute("return window.__remoteAssets.writes", vec![])
        .await?;
    ensure!(writes.json()[2]["body"]["auth"]["ssh"]["host_key"]["mode"] == "ignore");
    ensure!(writes.json()[2]["body"]["reset_host_key"] == false);
    h.row_button("app-repo", "Configure").await?;
    h.select_value("asset-host-key-mode", "tofu").await?;
    h.click(By::Id("asset-reset-host-key")).await?;
    h.modal_button("Save source").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let writes = h
        .driver
        .execute("return window.__remoteAssets.writes", vec![])
        .await?;
    ensure!(writes.json()[3]["body"]["reset_host_key"] == true);

    h.driver
        .execute(
            "history.pushState(null, '', '/' + arguments[0]); window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!("vms/{id}/boot/files"))],
        )
        .await?;
    h.button("Configure boot inputs").await?;
    h.select_value("asset-refresh-0", "on_start").await?;
    h.select_value("asset-refresh-1", "on_start").await?;
    h.select_value("asset-install-1", "once").await?;
    ensure!(h.value("asset-refresh-1").await? == "cached");
    ensure!(
        !h.visible_element(By::Id("asset-refresh-1"))
            .await?
            .is_enabled()
            .await?
    );
    h.select_value("asset-directory-mode-1", "overlay").await?;
    h.click(By::Css("button[aria-label='About Existing contents']"))
        .await?;
    h.text("Overlay overwrites matching paths and keeps unrelated files.")
        .await?;
    h.click(By::Css(
        "[role='dialog'][aria-label='Existing contents'] button[aria-label='Close dialog']",
    ))
    .await?;
    let attachment_layout = h.driver.execute(r#"
        const top=id=>document.getElementById(id).getBoundingClientRect().top;
        const source=top('attachment-source-1');
        return Math.abs(source-top('vm-asset-1'))<2 && Math.abs(source-top('asset-destination-1'))<2;
    "#, vec![]).await?;
    ensure!(
        attachment_layout.json() == &json!(true),
        "attachment inputs are misaligned"
    );
    super::responsive_forms::check(h, "remote-asset-policies").await?;
    h.screenshot("remote-asset-attachment-policies").await?;
    h.modal_button("Save boot inputs").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let saved = h
        .driver
        .execute("return window.__remoteAssets.vm.spec.attachments", vec![])
        .await?;
    ensure!(saved.json()[0]["refresh"] == "on_start");
    ensure!(saved.json()[1]["refresh"] == "cached" && saved.json()[1]["install"] == "once");
    ensure!(saved.json()[1]["directory_mode"] == "overlay");
    ensure!(saved.json()[1]["attachment_id"] == "20000000-0000-4000-8000-000000000002");
    h.wait_js("String(window.__remoteAssets.refreshes.length)", "2")
        .await?;
    Ok(())
}
