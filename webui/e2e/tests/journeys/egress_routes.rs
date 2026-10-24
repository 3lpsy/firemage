use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::Value;
use thirtyfour::prelude::*;

const LONG_ALIAS: &str = "private-network-for-database-and-build-artifact-access";

pub async fn mixed(h: &Harness) -> Result<()> {
    let first = h.value("egress-rule-0-upstream-route").await?;
    ensure!(
        h.value("egress-tunnel-0-upstream-route").await? == "direct",
        "proxy creation changed another route"
    );
    super::super::egress_proxy_page::from_policy(h, "egress-tunnel-0-upstream-route").await?;
    h.fill("proxy-alias", LONG_ALIAS).await?;
    h.fill("proxy-url", "socks5://private.example.com:1080")
        .await?;
    super::super::egress_proxy_page::create_from_policy(h, "egress-tunnel-0-upstream-route")
        .await?;
    ensure!(
        h.value("egress-rule-0-upstream-route").await? == first,
        "tunnel proxy creation changed HTTP route"
    );
    let tunnel = h.value("egress-tunnel-0-upstream-route").await?;
    ensure!(
        tunnel != "direct" && tunnel != first,
        "new proxy did not return to its tunnel"
    );
    h.fill("egress-tunnel-0-allowed_ips", "10.20.0.0/16")
        .await?;
    h.click(By::Css("button[aria-label='Add HTTP rule']"))
        .await?;
    h.fill("egress-rule-1-host", "direct.example.com").await?;
    h.fill("egress-rule-1-allowed_ips", "203.0.113.0/24")
        .await?;
    h.select_value("egress-rule-1-upstream-route", &first)
        .await?;
    h.select_value("egress-rule-1-upstream-route", "direct")
        .await?;
    ensure!(
        h.element(By::Id("egress-rule-1-allowed_ips"))
            .await?
            .is_displayed()
            .await?,
        "direct route hid its CIDRs"
    );
    ensure!(
        h.value("egress-rule-1-allowed_ips").await? == "203.0.113.0/24",
        "route switch lost CIDRs"
    );
    super::super::websocket_egress::configure(h).await?;
    h.click(By::Css("button[aria-label='Add HTTP rule']"))
        .await?;
    h.fill("egress-rule-2-host", "blocked.example.com").await?;
    h.select_value("egress-rule-2-upstream-route", &first)
        .await?;
    h.click(By::Id("egress-rule-2-websocket")).await?;
    h.radio("egress-rule-2-action", "Deny").await?;
    h.absent(By::Id("egress-rule-2-websocket")).await?;
    h.absent(By::Id("egress-rule-2-upstream-route")).await?;
    super::super::responsive_forms::check(h, "policy-http-tunnel-rules").await?;
    layout(h, false).await?;
    let rect = h.driver.get_window_rect().await?;
    h.driver.set_window_rect(0, 0, 760, 1000).await?;
    layout(h, true).await?;
    h.element(By::Id("egress-tunnel-0-upstream-route"))
        .await?
        .scroll_into_view()
        .await?;
    h.screenshot("egress-routes-narrow").await?;
    h.driver
        .set_window_rect(
            rect.x,
            rect.y,
            rect.width.try_into()?,
            rect.height.try_into()?,
        )
        .await?;
    h.element(By::Id("egress-tunnel-0-upstream-route"))
        .await?
        .scroll_into_view()
        .await?;
    h.screenshot("egress-routes-desktop").await?;
    h.driver.execute(
        "document.getElementById('egress-rule-0-upstream-route').closest('fieldset').scrollIntoView({block:'start'})",
        vec![],
    ).await?;
    h.screenshot("egress-http-route-desktop").await?;
    Ok(())
}

async fn layout(h: &Harness, stacked: bool) -> Result<()> {
    let result = h.driver.execute(r#"
        const field = document.getElementById('egress-tunnel-0-upstream-route');
        const row = field.closest('.egress-rule-layout');
        const match = row.querySelector('.egress-match-fields').getBoundingClientRect();
        const connection = row.querySelector('.egress-connection-fields').getBoundingClientRect();
        const inputs = Array.from(row.querySelectorAll('input, select'));
        const bounds = row.getBoundingClientRect();
        const expectedHeight = matchMedia("(max-width:800px),(max-height:450px) and (max-width:1000px)").matches ? 44 : 37;
        return { stacked: connection.top >= match.bottom - 1,
            contained: inputs.every(input => { const r = input.getBoundingClientRect(); return r.left >= bounds.left - 1 && r.right <= bounds.right + 1; }),
            equalHeights: inputs.every(input => Math.abs(input.getBoundingClientRect().height - expectedHeight) < 1),
            aligned: Math.abs(match.top - connection.top) < 1,
            inputsAligned: Math.abs(row.querySelector('.egress-match-fields input').getBoundingClientRect().top - field.getBoundingClientRect().top) < 1 };
    "#, vec![]).await?.json().clone();
    ensure!(
        result["contained"] == true && result["equalHeights"] == true,
        "route fields overflow or have inconsistent heights: {result}"
    );
    ensure!(
        result["stacked"] == stacked,
        "unexpected route layout: {result}"
    );
    if !stacked {
        ensure!(
            result["aligned"] == true && result["inputsAligned"] == true,
            "connection and destination fields do not align: {result}"
        );
    }
    Ok(())
}

pub fn saved(policy: &Value) -> Result<()> {
    super::super::websocket_egress::saved(policy)?;
    let rules = policy["policy"]["http"]["rules"]
        .as_array()
        .context("rules")?;
    ensure!(
        rules[1]["connection"]["route"]["mode"] == "direct",
        "direct route not saved"
    );
    ensure!(
        rules[1]["allowed_ips"] == serde_json::json!(["203.0.113.0/24"]),
        "direct route lost constraints"
    );
    ensure!(
        rules[2].get("connection").is_none(),
        "deny rule submitted an upstream"
    );
    ensure!(
        policy["policy"]["tunnels"][0]["connection"]["route"]["proxy"]
            != rules[0]["connection"]["route"]["proxy"],
        "distinct routes collapsed"
    );
    Ok(())
}
