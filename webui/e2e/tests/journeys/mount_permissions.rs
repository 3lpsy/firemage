use anyhow::{Context, Result};
use firemage_webui_e2e::{Harness, PASSWORD};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn sharing(h: &Harness, mount: &str) -> Result<()> {
    let user: Value = h
        .client
        .post(format!("{}/v1/users", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"username":"mount-reader","password":PASSWORD,"admin":false}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let reader = user["id"].as_str().context("reader ID")?;
    h.navigate("Virtual machines").await?;
    h.navigate("Mounts").await?;
    super::mounts::expand(h, "shared-files-newer").await?;
    h.select_value("mount-grant-user", reader).await?;
    h.select_value("mount-grant-access", "read").await?;
    super::responsive_forms::check(h, "mount-grant").await?;
    super::responsive_vm::table_view(h, "mount-grant").await?;
    h.button("Grant access").await?;
    h.text("Read only").await?;
    h.logout().await?;
    h.login("mount-reader").await?;
    h.navigate("Mounts").await?;
    h.text("shared-files-newer").await?;
    h.absent(By::XPath("//button[normalize-space(.)='Create mount']"))
        .await?;
    h.absent(By::Css("button[aria-label='Toggle object-files details']"))
        .await?;
    super::mounts::expand(h, "shared-files-newer").await?;
    for label in ["Edit", "Delete", "Grant access"] {
        h.absent(By::XPath(format!("//button[normalize-space(.)='{label}']")))
            .await?;
    }
    h.screenshot("mount-read-only").await?;
    super::mount_editor_page::read_only(h, mount).await?;
    let auth: Value = h
        .client
        .post(format!("{}/v1/auth/login", h.url))
        .json(&json!({"username":"mount-reader","password":PASSWORD}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let token = auth["token"].as_str().context("reader token")?;
    let list: Value = h
        .client
        .get(format!("{}/v1/mounts", h.url))
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    anyhow::ensure!(
        list.as_array().context("reader mounts")?.len() == 1
            && list[0]["grants"].as_array().is_some_and(Vec::is_empty),
        "reader saw unrelated mounts or grants"
    );
    anyhow::ensure!(
        !h.client
            .get(format!("{}/v1/credential-providers", h.url))
            .bearer_auth(token)
            .send()
            .await?
            .status()
            .is_success(),
        "read-only member could access credential providers"
    );
    h.logout().await?;
    h.login("admin").await?;
    h.navigate("Mounts").await?;
    super::mounts::expand(h, "shared-files-newer").await?;
    h.element(By::XPath("//button[normalize-space(.)='Revoke']"))
        .await?;
    h.button("Revoke").await?;
    h.absent(By::XPath("//button[normalize-space(.)='Revoke']"))
        .await?;
    anyhow::ensure!(
        !h.client
            .get(format!("{}/v1/mounts/{mount}", h.url))
            .bearer_auth(token)
            .send()
            .await?
            .status()
            .is_success(),
        "revoked mount grant still permits reads"
    );
    Ok(())
}

pub async fn alignment(h: &Harness) -> Result<()> {
    let result = h.driver.execute(r#"
        const select = document.getElementById('mount-direction-0');
        const button = document.querySelector("button[aria-label='Detach mount 1']");
        const label = document.querySelector("label[for='mount-direction-0']");
        const rect = button.getBoundingClientRect(), field = select.getBoundingClientRect();
        const heading = label.getBoundingClientRect();
        return rect.bottom <= field.top + 2 && rect.top <= heading.bottom && rect.bottom >= heading.top;
    "#, vec![]).await?;
    anyhow::ensure!(
        result.json() == &json!(true),
        "mount detach button wrapped below its field"
    );
    h.screenshot("vm-mount-form-alignment").await?;
    Ok(())
}
