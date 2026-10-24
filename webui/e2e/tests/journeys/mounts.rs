use anyhow::{Context, Result};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn mounts(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let provider = super::mount_providers::create(h).await?;
    let object = super::mount_providers::object_mount(h, &provider).await?;
    h.navigate("Mounts").await?;
    h.button("Create mount").await?;
    super::mount_editor_page::create(h).await?;
    h.fill("mount-name", "local-files").await?;
    h.fill("mount-host-directory", &h.mount_directory()).await?;
    anyhow::ensure!(
        h.value("mount-include").await? == "**",
        "new mount must include all paths"
    );
    h.button("Create mount").await?;
    h.absent(By::Css(".mount-editor")).await?;
    h.text("local-files").await?;
    let local = find(h, "local-files").await?;
    anyhow::ensure!(
        local["source"]["path"] == h.mount_directory(),
        "local path did not persist"
    );
    h.button("Create mount").await?;
    h.fill("mount-name", "shared-files").await?;
    h.select_value("mount-source", "remote").await?;
    h.fill("mount-endpoint-name", "browser-client").await?;
    h.select_value("mount-conflict", "vm-wins").await?;
    h.fill("mount-include", "src/**\nREADME.md").await?;
    h.button("Exclude").await?;
    h.fill("mount-ignore", "target/\n*.tmp").await?;
    h.button("Include").await?;
    anyhow::ensure!(
        h.value("mount-include").await? == "src/**\nREADME.md",
        "switching pattern tabs lost include draft"
    );
    h.button("Exclude").await?;
    h.button("Create mount").await?;
    h.absent(By::Css(".mount-editor")).await?;
    h.text("shared-files").await?;
    let remote = find(h, "shared-files").await?;
    let id = remote["id"].as_str().context("remote mount ID")?;
    anyhow::ensure!(
        remote["conflict_policy"] == "vm-wins"
            && remote["ignore"] == json!(["target/", "*.tmp"])
            && remote["include"] == json!(["src/**", "README.md"]),
        "mount policy did not persist"
    );
    expand(h, "shared-files").await?;
    h.button("Edit").await?;
    super::mount_editor_page::edit(h, id, &local).await?;
    anyhow::ensure!(
        !h.driver
            .find(By::Id("mount-source"))
            .await?
            .is_enabled()
            .await?,
        "source identity is editable"
    );
    anyhow::ensure!(
        h.value("mount-conflict").await? == "vm-wins",
        "edit lost conflict selection"
    );
    anyhow::ensure!(
        h.value("mount-ignore").await? == "target/\n*.tmp",
        "edit lost ignore rules"
    );
    let mut update = remote.clone();
    update["name"] = "shared-files-newer".into();
    let body = definition_update(&update);
    h.client
        .put(format!("{}/v1/mounts/{id}", h.url))
        .bearer_auth(&h.token)
        .json(&body)
        .send()
        .await?
        .error_for_status()?;
    h.fill("mount-name", "stale-mount").await?;
    h.button("Save mount").await?;
    h.text("catalog revision changed").await?;
    anyhow::ensure!(
        h.value("mount-name").await? == "stale-mount",
        "conflict discarded the mount draft"
    );
    h.screenshot("mount-edit-page-conflict").await?;
    h.button("Cancel").await?;
    h.modal_button("Discard changes").await?;
    h.button("Refresh").await?;
    h.text("shared-files-newer").await?;
    anyhow::ensure!(
        h.api(&format!("/v1/mounts/{id}")).await?["name"] == "shared-files-newer",
        "stale mount editor overwrote a newer revision"
    );
    super::mount_permissions::sharing(h, id).await?;
    attach(h, id).await?;
    h.navigate("Mounts").await?;
    expand(h, "shared-files-newer").await?;
    h.button("Delete").await?;
    h.modal_button("Delete mount").await?;
    h.text("detach VMs before stopping a mount worker").await?;
    let vm = h.api("/v1/vms").await?[0].clone();
    let vm_id = vm["id"].as_str().context("VM ID")?;
    h.driver
        .goto(format!("{}#vms/{vm_id}/storage/mounts", h.url))
        .await?;
    h.button("Configure mounts").await?;
    super::mount_permissions::alignment(h).await?;
    h.click(By::Css("button[aria-label='Detach mount 1']"))
        .await?;
    h.modal_button("Save mounts").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let detached = h.api(&format!("/v1/vms/{vm_id}")).await?;
    let mounts = &detached["spec"]["mounts"];
    anyhow::ensure!(
        mounts.is_null() || mounts.as_array().is_some_and(Vec::is_empty),
        "detaching mount did not persist"
    );
    h.navigate("Mounts").await?;
    delete(h, "shared-files-newer").await?;
    delete(h, "local-files").await?;
    delete(h, "object-files").await?;
    anyhow::ensure!(
        h.api("/v1/mounts")
            .await?
            .as_array()
            .context("mount list")?
            .is_empty(),
        "mount deletions did not persist"
    );
    anyhow::ensure!(
        h.api(&format!("/v1/credential-providers/{provider}"))
            .await?
            .is_object(),
        "mount deletion deleted its provider"
    );
    super::mount_providers::remove(h).await?;
    let response = h
        .client
        .get(format!("{}/v1/mounts/{object}", h.url))
        .bearer_auth(&h.token)
        .send()
        .await?;
    anyhow::ensure!(
        response.status() == reqwest::StatusCode::NOT_FOUND,
        "deleted object mount remains accessible"
    );
    Ok(())
}

async fn attach(h: &Harness, mount: &str) -> Result<()> {
    h.navigate("Virtual machines").await?;
    h.button("+ Create VM").await?;
    h.fill("vm-name", "mounted-vm").await?;
    h.select_kernel("kernel").await?;
    h.fill("vm-rootfs", "alpine:3.22").await?;
    h.button("Attachments").await?;
    h.button("+ Attach mount").await?;
    h.select_value("mount-choice-0", mount).await?;
    anyhow::ensure!(
        !h.element(By::Id("mount-startup-0"))
            .await?
            .is_selected()
            .await?,
        "new mounts did not default to Background"
    );
    h.click(By::Id("mount-startup-0")).await?;
    super::mount_permissions::alignment(h).await?;
    h.button("+ Attach mount").await?;
    h.element(By::Css("button[aria-label='Detach mount 2']"))
        .await?
        .click()
        .await?;
    h.absent(By::Id("mount-choice-1")).await?;
    h.fill("mount-path-0", "/workspace/shared").await?;
    h.select_value("mount-direction-0", "host-to-vm").await?;
    h.click(By::Id("mount-read-only-0")).await?;
    h.fill("mount-uid-0", "1234").await?;
    h.fill("mount-gid-0", "1234").await?;
    h.fill("mount-file-mode-0", "0640").await?;
    h.fill("mount-directory-mode-0", "0750").await?;
    h.fill("mount-xattrs-0", "user.comment").await?;
    h.button("Create VM").await?;
    h.absent(By::Css(".vm-editor-page")).await?;
    let vm = h.api("/v1/vms").await?[0].clone();
    let attachment = &vm["spec"]["mounts"][0];
    anyhow::ensure!(
        attachment["mount_id"] == mount
            && attachment["startup"] == "blocking"
            && attachment["direction"] == "host-to-vm"
            && attachment["read_only"] == true
            && attachment["permissions"]["file_mode"] == 416
            && attachment["permissions"]["uid"] == 1234,
        "VM attachment lost direction or permissions"
    );
    let id = vm["id"].as_str().context("VM ID")?;
    h.driver
        .goto(format!("{}#vms/{id}/storage/mounts", h.url))
        .await?;
    h.text("/workspace/shared").await?;
    expand(h, "shared-files-newer").await?;
    h.text("Next boot: Wait for initial sync").await?;
    h.button("Configure mounts").await?;
    anyhow::ensure!(
        h.element(By::Id("mount-read-only-0"))
            .await?
            .is_selected()
            .await?,
        "attachment editor lost read-only access"
    );
    super::mount_permissions::alignment(h).await?;
    anyhow::ensure!(
        h.value("mount-path-0").await? == "/workspace/shared",
        "attachment editor lost destination"
    );
    anyhow::ensure!(
        h.value("mount-choice-0").await? == mount
            && h.value("mount-direction-0").await? == "host-to-vm",
        "attachment editor lost mount or direction selection"
    );
    anyhow::ensure!(
        h.element(By::Id("mount-startup-0"))
            .await?
            .is_selected()
            .await?,
        "attachment editor lost Blocking startup"
    );
    h.click(By::Id("mount-startup-0")).await?;
    let mut concurrent = vm["spec"].clone();
    concurrent["memory_mib"] = 768.into();
    h.client
        .put(format!("{}/v1/vms/{id}", h.url))
        .bearer_auth(&h.token)
        .json(&concurrent)
        .send()
        .await?
        .error_for_status()?;
    h.fill("mount-path-0", "/workspace/renamed").await?;
    h.modal_button("Save mounts").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let current = h.api(&format!("/v1/vms/{id}")).await?;
    anyhow::ensure!(
        current["spec"]["memory_mib"] == 768
            && current["spec"]["mounts"][0]["guest_path"] == "/workspace/renamed"
            && current["spec"]["mounts"][0]["startup"]
                .as_str()
                .unwrap_or("background")
                == "background",
        "saving mounts overwrote concurrent unrelated VM configuration"
    );
    h.screenshot("vm-mount-attachments").await?;
    super::mount_status::stable_status(h, &current).await?;
    Ok(())
}
async fn find(h: &Harness, name: &str) -> Result<Value> {
    h.api("/v1/mounts")
        .await?
        .as_array()
        .context("mount list")?
        .iter()
        .find(|row| row["name"] == name)
        .cloned()
        .context("created mount")
}
pub async fn expand(h: &Harness, name: &str) -> Result<()> {
    let button = h
        .element(By::Css(format!(
            "button[aria-label='Toggle {name} details']"
        )))
        .await?;
    if button.attr("aria-expanded").await?.as_deref() != Some("true") {
        button.click().await?;
    }
    Ok(())
}
async fn delete(h: &Harness, name: &str) -> Result<()> {
    expand(h, name).await?;
    h.button("Delete").await?;
    h.modal_button("Delete mount").await?;
    h.absent(By::Css(format!(
        "button[aria-label='Toggle {name} details']"
    )))
    .await
}
pub(super) fn definition_update(row: &Value) -> Value {
    let mut body = row.clone();
    for key in ["id", "owner_id", "attachments", "grants", "can_write"] {
        body.as_object_mut().unwrap().remove(key);
    }
    body
}
