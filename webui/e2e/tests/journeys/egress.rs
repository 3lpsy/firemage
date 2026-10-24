#[path = "egress_ordered.rs"]
mod ordered;
#[path = "egress_routes.rs"]
mod routes;
use anyhow::{Context, Result};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn egress(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    h.navigate("Credentials").await?;
    h.tab("Secrets").await?;
    h.button("Create secret").await?;
    h.fill("secret-name", "cloud-token").await?;
    h.fill("secret-value", "browser-fixture-private-value")
        .await?;
    h.modal_button("Save secret").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.text("cloud-token").await?;
    anyhow::ensure!(
        !h.api("/v1/secrets")
            .await?
            .to_string()
            .contains("browser-fixture-private-value"),
        "secret metadata exposed a value"
    );
    h.button("Edit secret").await?;
    anyhow::ensure!(
        h.value("secret-value").await?.is_empty(),
        "replace form revealed a saved secret"
    );
    h.fill("secret-value", "browser-fixture-replaced-value")
        .await?;
    h.modal_button("Save secret").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.screenshot("secrets").await?;

    h.navigate("Networks").await?;
    h.button("+ Create network").await?;
    h.fill("network-name", "proxy-net").await?;
    h.radio("network-policy", "Firemage only").await?;
    h.modal_button("Save network").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.navigate("Virtual machines").await?;
    h.button("+ Create VM").await?;
    h.fill("vm-name", "proxy-runner").await?;
    h.select_kernel("kernel").await?;
    h.radio("asset-source", "Local Disk").await?;
    h.fill("vm-rootfs", &h.asset("root.ext4")).await?;
    h.fill("vm-memory", "").await?;
    h.button("Network").await?;
    h.select_network("proxy-net").await?;
    // The editor fills the suggested address after a fetch; typing before it lands races it.
    h.wait_filled("vm-address").await?;
    h.fill("vm-address", "172.30.0.2").await?;
    h.element(By::Css("button[aria-controls='vm-section-egress']"))
        .await?
        .click()
        .await?;
    h.button("Create policy").await?;
    h.fill("policy-alias", "shared-review").await?;
    h.element(By::Id("egress-http-enabled"))
        .await?
        .click()
        .await?;
    h.click(By::Css("button[aria-label='Add HTTP rule']"))
        .await?;
    h.fill("egress-rule-0-host", "api.openai.com").await?;
    h.fill("egress-rule-0-timeout_secs", "600").await?;
    super::egress_controls::folded_http_switch(h).await?;
    h.element(By::Css(".egress-credentials summary"))
        .await?
        .click()
        .await?;
    h.button("+ Add injected header").await?;
    h.select_value("rule-0-header-0-secret", "cloud-token")
        .await?;
    h.radio("rule-0-signing", "HMAC SHA-256").await?;
    h.select_value("rule-0-signing-key-secret", "cloud-token")
        .await?;
    h.button("TCP tunnels").await?;
    h.button("+ Add TCP tunnel").await?;
    h.fill("egress-tunnel-0-name", "database").await?;
    h.fill("egress-tunnel-0-target_host", "db.example.com")
        .await?;
    super::egress_proxy_page::from_policy(h, "egress-rule-0-upstream-route").await?;
    super::egress_proxy_page::nested_drafts(h, "egress-rule-0-upstream-route").await?;
    h.fill("proxy-alias", "shared-exit").await?;
    h.fill("proxy-url", "https://proxy.example.com:3128")
        .await?;
    h.fill("proxy-username-literal", "runner").await?;
    h.select_value("proxy-password-secret", "cloud-token")
        .await?;
    h.screenshot("proxy-subpage").await?;
    super::egress_proxy_page::create_from_policy(h, "egress-rule-0-upstream-route").await?;
    // The new proxy's option appears once the proxy list reloads.
    h.wait_js(
        "document.getElementById('egress-rule-0-upstream-route')?.selectedOptions[0]?.text",
        "shared-exit",
    )
    .await
    .context("newly created proxy remained unavailable in its rule selector")?;
    anyhow::ensure!(
        h.value("rule-0-signing-key-secret").await? == "cloud-token",
        "creating a proxy lost signing credentials"
    );
    routes::mixed(h).await?;
    h.element(By::Css(".egress-editor-page h1"))
        .await?
        .scroll_into_view()
        .await?;
    h.screenshot("policy-page").await?;
    h.button("Create and select").await?;
    h.element(By::Id("vm-name")).await?;
    anyhow::ensure!(
        h.value("vm-name").await? == "proxy-runner" && h.value("vm-memory").await?.is_empty(),
        "creating a policy lost unfinished VM fields"
    );
    h.fill("vm-memory", "256").await?;
    h.button("Create VM").await?;
    h.absent(By::Css(".vm-editor-page")).await?;
    h.navigate("Virtual machines").await?;
    h.vm_details("proxy-runner").await?;
    vm_egress(h).await?;
    h.text("api.openai.com").await?;
    let vms = h.api("/v1/vms").await?;
    let id = vms[0]["id"].as_str().context("VM id")?;
    let policy_id = vms[0]["spec"]["egress_policies"][0]
        .as_str()
        .context("policy reference")?;
    let policy_path = format!("/v1/egress/policies/{policy_id}");
    let policy = h.api(&policy_path).await?;
    anyhow::ensure!(
        policy["policy"]["http"]["rules"][0]["headers"]["Authorization"]["secret"] == "cloud-token",
        "header secret reference was lost"
    );
    anyhow::ensure!(
        policy["policy"]["http"]["rules"][0]["signing"]["kind"] == "hmac_sha256",
        "HMAC signing was not saved"
    );
    anyhow::ensure!(
        policy["policy"]["http"]["rules"][0]["timeout_secs"] == 600,
        "upstream timeout was not saved"
    );
    let proxy_id = policy["policy"]["http"]["rules"][0]["connection"]["route"]["proxy"]
        .as_str()
        .context("proxy reference")?;
    routes::saved(&policy)?;
    let proxy = h.api(&format!("/v1/egress/proxies/{proxy_id}")).await?;
    anyhow::ensure!(
        proxy["proxy"]["password"]["secret"] == "cloud-token",
        "upstream secret was not saved"
    );
    let status = h.api(&format!("/v1/vms/{id}/egress")).await?;
    anyhow::ensure!(
        status["enabled"] == true && status["active"] == false,
        "defined VM listener state is wrong"
    );
    super::boot_inputs::boot_inputs(h).await?;
    let spec = &h.api("/v1/vms").await?[0]["spec"];
    anyhow::ensure!(
        spec["egress_policies"][0] == policy_id,
        "boot/environment editing lost policy binding"
    );
    anyhow::ensure!(
        !spec.to_string().contains("browser-fixture-replaced-value"),
        "VM definition exposed resolved secret"
    );
    h.button("Duplicate VM").await?;
    h.fill("vm-duplicate-name", "proxy-runner-copy").await?;
    h.modal_button("Duplicate VM").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let copies = h.api("/v1/vms").await?;
    anyhow::ensure!(
        copies
            .as_array()
            .context("VM list")?
            .iter()
            .all(|vm| vm["spec"]["egress_policies"][0] == policy_id),
        "duplicate did not reuse the shared policy"
    );
    h.navigate("Egress").await?;
    h.text("3 HTTP rules · 1 tunnel").await?;
    h.click(By::XPath(
        "//table[contains(@class,'catalog-table')]//tr[.//a[normalize-space()='shared-review']]/td[2][contains(normalize-space(),'shared-exit')]",
    ))
    .await?;
    let counts = h
        .driver
        .find_all(By::Css(".catalog-page .tabs .count"))
        .await?;
    let mut labels = Vec::new();
    for count in counts {
        labels.push(count.text().await?);
    }
    anyhow::ensure!(labels == ["1", "2"], "tab counts read {labels:?}");
    super::egress_controls::catalog_details(h, "shared-review").await?;
    h.text("Used by 2 VMs").await?;
    let disabled = h
        .driver
        .find(By::XPath("//button[normalize-space(.)='Delete policy']"))
        .await?;
    anyhow::ensure!(
        !disabled.is_enabled().await?,
        "policy used by a defined VM can be deleted"
    );
    h.text("proxy-runner").await?;
    h.tab("Upstream proxies").await?;
    h.click(By::LinkText("shared-exit")).await?;
    super::egress_controls::catalog_details(h, "shared-exit").await?;
    h.text("Used by 1 policies").await?;
    let disabled = h
        .driver
        .find(By::XPath("//button[normalize-space(.)='Delete proxy']"))
        .await?;
    anyhow::ensure!(
        !disabled.is_enabled().await?,
        "referenced proxy can be deleted"
    );
    h.tab("Egress policies").await?;
    h.click(By::LinkText("shared-review")).await?;
    h.button("Edit policy").await?;
    anyhow::ensure!(
        h.value("egress-rule-1-websocket-idle").await? == "600",
        "editing lost saved WebSocket timeout"
    );
    anyhow::ensure!(
        h.value("egress-rule-0-upstream-route").await? == proxy_id,
        "existing upstream was not selected after loading"
    );
    h.select_value("egress-rule-0-upstream-route", "direct")
        .await?;
    h.element(By::Css(".egress-credentials summary"))
        .await?
        .click()
        .await?;
    h.radio("rule-0-signing", "AWS SigV4").await?;
    h.fill("rule-0-signing-region", "us-east-1").await?;
    h.fill("rule-0-signing-service", "execute-api").await?;
    for name in ["access_key", "secret_key"] {
        h.select_value(&format!("rule-0-signing-{name}-secret"), "cloud-token")
            .await?;
    }
    anyhow::ensure!(
        h.value("egress-rule-0-upstream-route").await? == "direct",
        "direct route selection was lost after signing edits"
    );
    h.button("Save policy").await?;
    h.absent(By::Css(".egress-editor-page")).await?;
    let saved = h.api(&policy_path).await?;
    anyhow::ensure!(
        saved["policy"]["http"]["rules"][0]["connection"]["route"]["mode"] == "direct",
        "direct route was not saved"
    );
    anyhow::ensure!(
        saved["policy"]["http"]["rules"][0]["signing"]["kind"] == "aws_sigv4",
        "AWS signing was not saved"
    );
    super::egress_proxy_page::edit(h, proxy_id).await?;
    h.screenshot("upstream-catalog").await?;
    super::egress_loading::catalog_switching(h).await?;
    duplicate(h, proxy_id).await?;
    // Created after the tab count check above.
    super::egress_proxy_page::catalog_create(h).await?;
    ordered::ordered_and_socks(h, id, policy_id).await
}

// Duplicate opens the create page prefilled from the policy; saving adds a second policy.
async fn duplicate(h: &Harness, proxy_id: &str) -> Result<()> {
    h.tab("Egress policies").await?;
    h.click(By::LinkText("shared-review")).await?;
    h.button("Duplicate").await?;
    h.element(By::Css(".egress-editor-page")).await?;
    anyhow::ensure!(
        h.driver
            .current_url()
            .await?
            .fragment()
            .is_some_and(|f| f.ends_with("/duplicate")),
        "duplicate is not addressable"
    );
    anyhow::ensure!(
        h.value("policy-alias").await? == "shared-review-copy",
        "duplicate did not prefill the alias"
    );
    anyhow::ensure!(
        h.value("egress-rule-0-upstream-route").await? == "direct",
        "duplicate changed the direct upstream"
    );
    h.select_value("egress-rule-0-upstream-route", proxy_id)
        .await?;
    h.screenshot("policy-duplicate").await?;
    h.button("Create policy").await?;
    h.absent(By::Css(".egress-editor-page")).await?;
    h.element(By::Css(".catalog-drawer")).await?;
    h.text("shared-review-copy").await?;
    let policies = h.api("/v1/egress/policies").await?;
    let copy = policies
        .as_array()
        .context("policy list")?
        .iter()
        .find(|policy| policy["alias"] == "shared-review-copy")
        .context("duplicated policy")?;
    anyhow::ensure!(
        copy["policy"]["http"]["rules"][0]["host"] == "api.openai.com"
            && copy["policy"]["tunnels"][0]["name"] == "database"
            && copy["policy"]["http"]["rules"][0]["connection"]["route"]["proxy"] == proxy_id
            && copy["policy"]["http"]["rules"][1]["connection"]["route"]["mode"] == "direct"
            && copy["policy"]["tunnels"][0]["connection"]["route"]["mode"] == "proxy",
        "duplicate lost rules, tunnels or the chosen upstream: {copy}"
    );
    Ok(())
}

async fn vm_egress(h: &Harness) -> Result<()> {
    h.element(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Egress']",
    ))
    .await?
    .click()
    .await?;
    h.element(By::Css("table.egress-policy-order")).await?;
    h.wait_js(
        "document.documentElement.scrollWidth <= window.innerWidth ? 'contained' : 'overflow'",
        "contained",
    )
    .await?;
    h.screenshot("vm-policy-table").await?;
    h.button("Proxy").await?;
    h.element(By::Id("vm-proxy-environment")).await?;
    h.text("/firemage/input/firemage/ca.pem").await?;
    h.button("Tunnels").await?;
    h.element(By::Css(".egress-tunnels-table")).await?;
    h.text("database").await?;
    h.button("Rules").await?;
    h.element(By::Css(".egress-rules-table")).await?;
    h.element(By::XPath(
        "//table[contains(@class,'egress-rules-table')]//th[normalize-space(.)='Methods']",
    ))
    .await?;
    Ok(())
}
