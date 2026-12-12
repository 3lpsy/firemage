use crate::support::Harness;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn transfer(h: &Harness) -> Result<()> {
    let original = setup(h).await?;
    let original_id = original["id"].as_str().context("original ID")?;
    h.login("admin").await?;
    h.driver
        .goto(format!("{}/vms/{original_id}", h.url))
        .await?;
    h.element(By::Css(".vm-detail"))
        .await?
        .find(By::XPath(".//button[normalize-space(.)='Configuration']"))
        .await?
        .click()
        .await?;
    let source = h
        .element(By::Css("pre.config-export"))
        .await?
        .text()
        .await?;
    anyhow::ensure!(
        source.contains("kernel_alias = \"portable-linux\"")
            && source.contains("portable-source")
            && source.contains("portable-secret")
            && !source.contains("never-export-this-value")
            && !source.contains(
                original["spec"]["attachments"][0]["asset_id"]
                    .as_str()
                    .unwrap()
            ),
        "export did not use portable references or exposed a secret"
    );
    let download = h
        .element(By::XPath(
            "//a[@download='vm-config.toml' and normalize-space(.)='Export']",
        ))
        .await?;
    anyhow::ensure!(
        download
            .attr("href")
            .await?
            .unwrap_or_default()
            .starts_with("data:application/toml;charset=utf-8,"),
        "export download is missing"
    );
    anyhow::ensure!(
        h.driver.current_url().await?.path()
            == format!("/vms/{original_id}/overview/configuration"),
        "VM tab was not written to its URL"
    );
    h.driver.refresh().await?;
    h.element(By::Css("pre.config-export")).await?;
    h.element(By::XPath("//*[@id='vm-detail']//div[contains(@class,'tabs')]/button[normalize-space(.)='Environment']"))
        .await?.click().await?;
    h.element(By::XPath("//*[@id='vm-detail']//div[contains(@class,'tabs')]/button[contains(@class,'active') and normalize-space(.)='Environment']")).await?;
    h.driver.back().await?;
    h.element(By::Css("pre.config-export")).await?;
    h.driver.forward().await?;
    h.element(By::XPath("//*[@id='vm-detail']//div[contains(@class,'tabs')]/button[contains(@class,'active') and normalize-space(.)='Environment']")).await?;
    // Configuration is an Overview sub tab, so the top-level tab comes first.
    h.element(By::XPath(
        "//*[@id='vm-detail']//div[contains(@class,'tabs')]/button[normalize-space(.)='Overview']",
    ))
    .await?
    .click()
    .await?;
    h.element(By::XPath("//*[@id='vm-detail']//div[contains(@class,'sub-tab-bar')]//button[normalize-space(.)='Configuration']"))
        .await?.click().await?;
    h.element(By::Css("pre.config-export")).await?;
    h.screenshot("vm-config-export").await?;
    let exact = h.api(&format!("/v1/vms/{original_id}/config")).await?["toml"]
        .as_str()
        .unwrap()
        .to_owned();
    super::clipboard::copy(h, "Copy VM configuration", &exact).await?;

    h.navigate("Virtual machines").await?;
    h.button("Import").await?;
    h.fill("vm-import-toml", &source).await?;
    h.fill("vm-import-name", "portable-import").await?;
    h.modal_button("Validate references").await?;
    h.text("Resolved references").await?;
    h.text("Guest addresses: 10.78.0.3").await?;
    super::responsive_forms::check(h, "vm-import-preview").await?;
    h.screenshot("vm-config-import-preview").await?;
    h.modal_button("Import VM").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let imported = find(h, "portable-import").await?;
    check_copy(&original, &imported, "10.78.0.3")?;

    h.driver
        .goto(format!("{}/vms/{original_id}", h.url))
        .await?;
    h.button("Duplicate VM").await?;
    h.fill("vm-duplicate-name", "portable-copy").await?;
    super::responsive_forms::check(h, "vm-duplicate").await?;
    h.screenshot("vm-duplicate").await?;
    h.modal_button("Duplicate VM").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let duplicate = find(h, "portable-copy").await?;
    check_copy(&original, &duplicate, "10.78.0.4")?;
    anyhow::ensure!(
        duplicate["spec"]["network"]["mac"] != imported["spec"]["network"]["mac"],
        "copies reused a MAC"
    );
    anyhow::ensure!(
        h.api(&format!("/v1/vms/{original_id}")).await?["spec"] == original["spec"],
        "transfer changed the source VM"
    );
    // Route navigation replaces a dirty editor only after confirming its discard.
    for vm in [&duplicate, &original] {
        let id = vm["id"].as_str().context("VM ID")?;
        h.driver
            .execute(
                "history.pushState(null, '', '/' + arguments[0]); window.dispatchEvent(new PopStateEvent('popstate'));",
                vec![json!(format!("vms/{id}"))],
            )
            .await?;
        let name = vm["spec"]["name"].as_str().context("VM name")?;
        h.element(By::XPath(format!("//*[@class='vm-full-page' or contains(@class,'vm-full-page')]//h2[normalize-space(.)='{name}']"))).await?;
    }
    for (index, vm) in [&original, &duplicate].into_iter().enumerate() {
        let id = vm["id"].as_str().context("VM ID")?;
        h.driver
            .execute(
                "history.pushState(null, '', '/' + arguments[0]); window.dispatchEvent(new PopStateEvent('popstate'));",
                vec![json!(format!("vms/{id}/edit"))],
            )
            .await?;
        if index > 0 {
            h.text("Discard unsaved changes?").await?;
            h.modal_button("Discard changes").await?;
        }
        let expected = vm["spec"]["name"].as_str().context("VM name")?;
        // Route replacement can detach the old input between lookup and reading its value.
        h.wait_js("document.getElementById('vm-name')?.value ?? ''", expected)
            .await?;
        h.fill("vm-name", "discard-this-draft").await?;
    }
    h.button("Cancel").await?;
    h.modal_button("Discard changes").await?;
    Ok(())
}

fn check_copy(original: &Value, copied: &Value, address: &str) -> Result<()> {
    anyhow::ensure!(
        copied["id"] != original["id"] && copied["state"] == "defined",
        "copy reused identity or started the VM"
    );
    let mut expected = original["spec"].clone();
    expected["name"] = copied["spec"]["name"].clone();
    expected["network"]["address"] = json!(address);
    expected["network"]["mac"] = copied["spec"]["network"]["mac"].clone();
    for (index, attachment) in expected["attachments"]
        .as_array_mut()
        .context("original attachments")?
        .iter_mut()
        .enumerate()
    {
        let copied_id = &copied["spec"]["attachments"][index]["attachment_id"];
        anyhow::ensure!(
            copied_id.as_str().is_some_and(|id| !id.is_empty())
                && copied_id != &attachment["attachment_id"],
            "copy reused an asset installation identity"
        );
        attachment["attachment_id"] = copied_id.clone();
    }
    anyhow::ensure!(
        copied["spec"]["network"]["mac"] != original["spec"]["network"]["mac"]
            && copied["spec"] == expected,
        "copy lost configuration or fresh network identity"
    );
    Ok(())
}

async fn find(h: &Harness, name: &str) -> Result<Value> {
    h.api("/v1/vms")
        .await?
        .as_array()
        .context("VM list")?
        .iter()
        .find(|vm| vm["spec"]["name"] == name)
        .cloned()
        .context("copied VM")
}

async fn setup(h: &Harness) -> Result<Value> {
    h.client
        .put(format!("{}/v1/kernels/vmlinux", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"alias":"portable-linux"}))
        .send()
        .await?
        .error_for_status()?;
    h.client
        .put(format!("{}/v1/secrets/portable-secret", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"value":"never-export-this-value"}))
        .send()
        .await?
        .error_for_status()?;
    h.client.post(format!("{}/v1/networks", h.url)).bearer_auth(&h.token)
        .json(&json!({"name":"portable-net","subnet":"10.78.0.0/24","gateway":"10.78.0.1","policy":{"mode":"firemage-only"}}))
        .send().await?.error_for_status()?;
    let asset: Value = h
        .client
        .post(format!(
            "{}/v1/assets?alias=portable-source&filename=source.tar",
            h.url
        ))
        .bearer_auth(&h.token)
        .body("portable source")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let network = h.api("/v1/networks/portable-net/suggestion").await?;
    Ok(h.client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({
            "name":"portable-original", "kernel":{"kind":"kernel","name":"vmlinux"},
            "rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":2048,"connection":{"route":{"mode":"direct"}}},
            "kind":"job",
            "workload":{"command":["echo","review"]},
            "network":network,"environment":{"MODEL_KEY":{"secret":"portable-secret"}},
            "attachments":[{"asset_id":asset["id"],"destination":"/workspace/source.tar"}],
            "secret_attachments":[{"secret":"portable-secret","destination":"/root/auth.json"}],
            "metadata":{"job":"portable-review"}
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}
