use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn ordered_and_socks(h: &Harness, vm: &str, first: &str) -> Result<()> {
    h.driver
        .goto(format!("{}#egress/policies/new", h.url))
        .await?;
    h.fill("policy-alias", "socks-destinations").await?;
    h.button("SOCKS destination rules").await?;
    h.click(By::Id("egress-socks-enabled")).await?;
    h.click(By::Css("button[aria-label='Add SOCKS rule']"))
        .await?;
    h.fill("socks-0-destination", "api.example.com").await?;
    h.fill("socks-0-first", "443").await?;
    h.fill("socks-0-last", "444").await?;
    h.radio("socks-0-transport", "UDP").await?;
    h.click(By::Id("egress-socks-enabled")).await?;
    h.absent(By::Id("socks-0-destination")).await?;
    h.click(By::Id("egress-socks-enabled")).await?;
    ensure!(
        h.value("socks-0-destination").await? == "api.example.com",
        "SOCKS switch lost draft rules"
    );
    super::super::egress_controls::rule_heading_alignment(h).await?;
    h.button("Create policy").await?;
    h.absent(By::Css(".egress-editor-page")).await?;
    let policies = h.api("/v1/egress/policies").await?;
    let policy = policies
        .as_array()
        .context("policies")?
        .iter()
        .find(|row| row["alias"] == "socks-destinations")
        .context("SOCKS policy")?;
    let second = policy["id"].as_str().context("SOCKS policy id")?;
    ensure!(
        policy["policy"]["socks"][0]["transport"] == "udp"
            && policy["policy"]["socks"][0]["ports"]["last"] == 444,
        "SOCKS rule form lost protocol or numeric bounds"
    );
    ensure!(
        policy["policy"]["socks"][0]["connection"]["route"]["mode"] == "direct",
        "new SOCKS rule lacks explicit route"
    );
    h.driver
        .goto(format!("{}#vms/{vm}/egress/policy", h.url))
        .await?;
    apply_disabled(h).await?;
    h.click(By::Css("button[aria-label='Add policy']")).await?;
    let picker = h.element(By::Id("vm-egress-policy")).await?;
    thirtyfour::components::SelectElement::new(&picker)
        .await?
        .select_by_value(second)
        .await?;
    h.modal_button("Add policy").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.wait_js(
        "document.querySelector('.egress-policy-order tbody tr:last-child strong')?.textContent",
        "socks-destinations",
    )
    .await?;
    h.click(By::Css("button[aria-label='Move socks-destinations up']"))
        .await?;
    h.button("Apply").await?;
    h.text("Egress settings applied.").await?;
    let saved = h.api(&format!("/v1/vms/{vm}")).await?;
    ensure!(
        saved["spec"]["egress_policies"] == json!([second, first]),
        "ordered attachments were not saved"
    );
    h.click(By::Css("button[aria-label='Remove socks-destinations']"))
        .await?;
    let mut concurrent = saved["spec"].clone();
    concurrent["name"] = json!("egress-concurrent-edit");
    h.api_put(
        &format!("/v1/vms/{vm}"),
        &concurrent,
        saved["spec_revision"].as_str(),
    )
    .await?;
    h.button("Apply").await?;
    h.text("VM configuration changed; reload before saving")
        .await?;
    ensure!(
        h.api(&format!("/v1/vms/{vm}")).await?["spec"]["egress_policies"] == json!([second, first]),
        "stale draft replaced ordered attachments"
    );
    h.click(By::Css("button[aria-label='Refresh egress']"))
        .await?;
    h.wait_js(
        "document.querySelector('.egress-policy-order tbody tr strong')?.textContent",
        "socks-destinations",
    )
    .await?;
    apply_disabled(h).await?;
    ensure!(
        h.api(&format!("/v1/vms/{vm}")).await?["spec"]["name"] == "egress-concurrent-edit",
        "reloaded settings lost the concurrent edit"
    );
    h.driver.refresh().await?;
    h.wait_js(
        "document.querySelector('.egress-policy-order tbody tr strong')?.textContent",
        "socks-destinations",
    )
    .await?;
    h.button("SOCKS5").await?;
    let status = h.api(&format!("/v1/vms/{vm}/egress")).await?;
    ensure!(
        status["socks"]["tcp_enabled"] == false
            && status["socks"]["udp_enabled"] == true
            && status["socks"]["configured"]["port"] == 1080,
        "attached SOCKS allow rule did not configure the matching transport"
    );
    h.text("FIREMAGE_SOCKS5_PROXY").await?;
    h.screenshot("socks-vm-endpoint").await?;
    h.button("Policy").await?;
    h.click(By::Css("button[aria-label='Remove socks-destinations']"))
        .await?;
    h.button("Apply").await?;
    h.text("Egress settings applied.").await?;
    ensure!(
        h.api(&format!("/v1/vms/{vm}")).await?["spec"]["egress_policies"] == json!([first]),
        "removing one attachment changed another"
    );
    ensure!(
        h.api(&format!("/v1/vms/{vm}/egress")).await?["socks"].is_null(),
        "removing the last SOCKS policy retained its listener"
    );
    h.driver.goto(format!("{}#egress/proxies", h.url)).await?;
    Ok(())
}

async fn apply_disabled(h: &Harness) -> Result<()> {
    h.wait_js(
        "Array.from(document.querySelectorAll('button')).find(button => button.textContent.trim() === 'Apply')?.disabled ? 'disabled' : 'enabled'",
        "disabled",
    ).await
}
