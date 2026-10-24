use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn unix_tunnels(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let grants = h.api("/v1/egress/unix-grants").await?;
    ensure!(
        grants.as_array().context("grants")?.len() == 1,
        "grant discovery leaked another owner"
    );
    ensure!(
        grants[0]["name"] == "device-service" && grants[0]["status"] == "missing",
        "incorrect grant observation: {grants}"
    );
    // Administrators see the peer identity, never the socket path or connector credentials.
    ensure!(
        grants[0].as_object().context("grant")?.len() == 4
            && grants[0]["peer_uid"] == 0
            && grants[0]["peer_uid_source"] == "configured",
        "discovery exposed host grant details: {grants}"
    );
    h.navigate("Egress").await?;
    h.button("Create policy").await?;
    h.fill("policy-alias", "device-access").await?;
    h.button("TCP tunnels").await?;
    h.button("+ Add TCP tunnel").await?;
    h.fill("egress-tunnel-0-name", "device").await?;
    h.fill("egress-tunnel-0-listen_port", "27015").await?;
    h.fill("egress-tunnel-0-target_host", "device.example")
        .await?;
    h.fill("egress-tunnel-0-target_port", "27016").await?;
    h.fill("egress-tunnel-0-allowed_ips", "10.0.0.0/8").await?;
    h.select_value("egress-tunnel-0-upstream-route", "direct")
        .await?;
    h.select_value("egress-tunnel-0-destination", "unix")
        .await?;
    h.absent(By::Id("egress-tunnel-0-upstream-route")).await?;
    h.absent(By::Id("egress-tunnel-0-allowed_ips")).await?;
    h.absent(By::Id("egress-tunnel-0-target_host")).await?;
    h.select_value("egress-tunnel-0-target_unix", "device-service")
        .await?;
    h.text("The socket is missing. Clients can connect after the host service starts.")
        .await?;
    h.select_value("egress-tunnel-0-destination", "tcp").await?;
    ensure!(
        h.value("egress-tunnel-0-target_host").await? == "device.example"
            && h.value("egress-tunnel-0-target_port").await? == "27016"
            && h.value("egress-tunnel-0-allowed_ips").await? == "10.0.0.0/8"
            && h.value("egress-tunnel-0-upstream-route").await? == "direct",
        "destination switch lost TCP draft"
    );
    h.select_value("egress-tunnel-0-destination", "unix")
        .await?;
    ensure!(
        h.value("egress-tunnel-0-target_unix").await? == "device-service",
        "destination switch lost Unix grant"
    );
    h.screenshot("unix-policy-desktop").await?;
    h.driver.set_window_rect(0, 0, 760, 1000).await?;
    h.element(By::Id("egress-tunnel-0-target_unix"))
        .await?
        .scroll_into_view()
        .await?;
    ensure!(
        h.driver
            .execute(
                "return document.documentElement.scrollWidth <= window.innerWidth",
                vec![]
            )
            .await?
            .json()
            == &serde_json::json!(true),
        "Unix tunnel controls overflow narrow viewport"
    );
    h.screenshot("unix-policy-narrow").await?;
    h.driver.set_window_rect(0, 0, 1440, 1000).await?;
    h.button("Create policy").await?;
    h.absent(By::Css(".egress-editor-page")).await?;
    h.text("Host socket: device-service").await?;
    let policies = h.api("/v1/egress/policies").await?;
    let policy = &policies[0];
    let id = policy["id"].as_str().context("policy id")?;
    let tunnel = &policy["policy"]["tunnels"][0];
    ensure!(
        tunnel["target_unix"] == "device-service",
        "Unix destination was lost"
    );
    for key in ["target_host", "target_port", "_destination"] {
        ensure!(
            tunnel.get(key).is_none(),
            "Unix destination persisted inactive field {key}"
        );
    }
    h.button("Edit policy").await?;
    h.button("TCP tunnels").await?;
    ensure!(
        h.value("egress-tunnel-0-destination").await? == "unix"
            && h.value("egress-tunnel-0-target_unix").await? == "device-service",
        "edit lost Unix selection"
    );
    h.select_value("egress-tunnel-0-destination", "tcp").await?;
    ensure!(
        h.value("egress-tunnel-0-upstream-route").await? == "direct",
        "a saved Unix destination did not initialize its new TCP route"
    );
    h.fill("egress-tunnel-0-target_host", "replacement.example")
        .await?;
    h.fill("egress-tunnel-0-target_port", "1234").await?;
    h.button("Save policy").await?;
    h.absent(By::Css(".egress-editor-page")).await?;
    let policy = h.api(&format!("/v1/egress/policies/{id}")).await?;
    let tunnel = &policy["policy"]["tunnels"][0];
    ensure!(
        tunnel["target_host"] == "replacement.example"
            && tunnel["target_port"] == 1234
            && tunnel.get("target_unix").is_none()
            && tunnel["connection"]["route"]["mode"] == "direct",
        "switching back persisted a mixed destination"
    );
    Ok(())
}
