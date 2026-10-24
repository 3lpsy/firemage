use anyhow::{Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn configure(h: &Harness) -> Result<()> {
    ensure!(
        !h.element(By::Id("egress-rule-1-websocket"))
            .await?
            .is_selected()
            .await?,
        "WebSockets enabled by default"
    );
    h.click(By::Id("egress-rule-1-websocket")).await?;
    ensure!(
        h.value("egress-rule-1-websocket-idle").await? == "300",
        "incorrect idle default"
    );
    h.fill("egress-rule-1-websocket-idle", "600").await?;
    h.click(By::Id("egress-rule-1-websocket")).await?;
    h.absent(By::Id("egress-rule-1-websocket-idle")).await?;
    h.click(By::Id("egress-rule-1-websocket")).await?;
    ensure!(
        h.value("egress-rule-1-websocket-idle").await? == "600",
        "toggle lost timeout draft"
    );
    ensure!(
        h.value("egress-rule-1-allowed_ips").await? == "203.0.113.0/24",
        "toggle lost CIDRs"
    );
    ensure!(
        h.value("egress-rule-1-upstream-route").await? == "direct",
        "toggle changed upstream"
    );
    h.element(By::Id("egress-rule-1-websocket"))
        .await?
        .scroll_into_view()
        .await?;
    h.screenshot("websocket-policy-desktop").await?;
    let rect = h.driver.get_window_rect().await?;
    h.driver.set_window_rect(0, 0, 760, 1000).await?;
    h.element(By::Id("egress-rule-1-websocket"))
        .await?
        .scroll_into_view()
        .await?;
    let geometry = h.driver.execute(r#"
        const c=document.querySelector('#egress-rule-1-websocket').closest('.egress-connection-fields').getBoundingClientRect();
        const t=document.querySelector('#egress-rule-1-websocket').getBoundingClientRect();
        const i=document.querySelector('#egress-rule-1-websocket-idle').getBoundingClientRect();
        return t.left>=c.left && t.right<=c.right+1 && i.left>=c.left && i.right<=c.right+1 && i.height>=44;
    "#,vec![]).await?;
    ensure!(
        geometry.json() == &json!(true),
        "WebSocket controls overflow or use inconsistent input height"
    );
    h.screenshot("websocket-policy-narrow").await?;
    h.driver
        .set_window_rect(
            rect.x,
            rect.y,
            rect.width.try_into()?,
            rect.height.try_into()?,
        )
        .await?;
    Ok(())
}

pub fn saved(policy: &Value) -> Result<()> {
    let rules = &policy["policy"]["http"]["rules"];
    ensure!(
        rules[0].get("websocket").is_none(),
        "existing rule gained WebSockets"
    );
    ensure!(
        rules[1]["websocket"]["idle_timeout_secs"] == 600,
        "WebSocket options not saved"
    );
    ensure!(
        rules[2].get("websocket").is_none(),
        "deny retained WebSocket capability"
    );
    Ok(())
}

pub async fn monitor(h: &Harness) -> Result<()> {
    h.select_value("network-protocol", "websocket").await?;
    h.absent(By::Css("button[aria-label='Toggle request 1 details']"))
        .await?;
    h.click(By::Css("button[aria-label='Toggle request 9 details']"))
        .await?;
    h.text("Open").await?;
    h.text("WebSocket messages are not recorded.").await?;
    let href = h
        .element(By::Css("a[download][href*='/network/export']"))
        .await?
        .attr("href")
        .await?
        .unwrap_or_default();
    ensure!(
        href.contains("protocol=websocket"),
        "export omitted protocol filter"
    );
    for id in ["network-port", "network-since", "network-until"] {
        h.element(By::Id(id)).await?;
    }
    h.screenshot("websocket-network-desktop").await?;
    h.driver
        .execute("window.__networkFetch.websocketClosed=true", vec![])
        .await?;
    h.text("Idle timeout").await?;
    ensure!(
        h.element(By::Css("button[aria-label='Toggle request 9 details']"))
            .await?
            .attr("aria-expanded")
            .await?
            .as_deref()
            == Some("true"),
        "poll lost expanded row"
    );
    h.text("8.0 KiB").await?;
    let rect = h.driver.get_window_rect().await?;
    h.driver.set_window_rect(0, 0, 760, 1000).await?;
    let grouped_dates = h
        .driver
        .execute(
            r#"
        return ['network-since', 'network-until'].every(id => {
            const label=document.querySelector(`label[for='${id}']`).getBoundingClientRect();
            const input=document.getElementById(id).getBoundingClientRect();
            return label.left >= 0 && label.right <= input.left && input.right <= window.innerWidth
                && Math.abs((label.top+label.bottom)-(input.top+input.bottom)) < 2;
        });
    "#,
            vec![],
        )
        .await?;
    ensure!(
        grouped_dates.json() == &json!(true),
        "date filter labels detached from inputs"
    );
    h.screenshot("websocket-network-narrow").await?;
    h.driver
        .set_window_rect(
            rect.x,
            rect.y,
            rect.width.try_into()?,
            rect.height.try_into()?,
        )
        .await?;
    h.select_value("network-protocol", "http").await?;
    h.absent(By::Css("button[aria-label='Toggle request 9 details']"))
        .await?;
    h.element(By::Css("button[aria-label='Toggle request 1 details']"))
        .await?;
    h.select_value("network-protocol", "").await?;
    Ok(())
}
