use crate::support::Harness;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn ipv6(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    h.navigate("Networks").await?;
    h.button("+ Create network").await?;
    h.fill("network-name", "v6-only").await?;
    h.fill("network-subnet", "192.0.2.0/24").await?;
    h.radio("network-families", "IPv6").await?;
    h.absent(By::Id("network-subnet")).await?;
    h.fill("network-subnet6", "fd30:6::/64").await?;
    ensure!(
        h.value("network-gateway6").await? == "fd30:6::1",
        "IPv6 gateway did not follow subnet"
    );
    h.fill("network-gateway6", "fd30:6::10").await?;
    h.radio("network-families", "Dual stack").await?;
    ensure!(
        h.value("network-subnet").await? == "192.0.2.0/24",
        "switch lost IPv4 draft"
    );
    h.radio("network-families", "IPv4").await?;
    h.radio("network-families", "IPv6").await?;
    ensure!(
        h.value("network-gateway6").await? == "fd30:6::10",
        "switch lost manual IPv6 gateway"
    );
    h.screenshot("ipv6-network-desktop").await?;
    h.driver.set_window_rect(0, 0, 760, 1000).await?;
    h.screenshot("ipv6-network-narrow").await?;
    h.driver.set_window_rect(0, 0, 1440, 1000).await?;
    h.modal_button("Save network").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let networks = h.api("/v1/networks").await?;
    let v6 = &networks[0];
    ensure!(
        v6["subnet"].is_null() && v6["gateway"].is_null(),
        "IPv6-only network saved inactive IPv4 fields"
    );
    ensure!(
        v6["gateway6"] == "fd30:6::10",
        "manual IPv6 gateway was lost"
    );

    h.button("+ Create network").await?;
    h.fill("network-name", "dual-stack").await?;
    h.radio("network-families", "Dual stack").await?;
    h.fill("network-subnet", "192.0.2.0/24").await?;
    h.fill("network-subnet6", "fd30:7::/64").await?;
    h.screenshot("dual-stack-network").await?;
    h.modal_button("Save network").await?;
    h.absent(By::Css("[role='dialog']")).await?;

    h.navigate("Virtual machines").await?;
    h.button("+ Create VM").await?;
    h.fill("vm-name", "family-editor").await?;
    h.select_kernel("vmlinux").await?;
    h.fill("vm-rootfs", "alpine:3.22").await?;
    h.button("Workload").await?;
    h.fill("vm-workload-command", r#"["/bin/sh"]"#).await?;
    h.button("Network").await?;
    h.select_network("v6-only").await?;
    wait_address(h, "vm-address6", "fd30:6::11").await?;
    h.absent(By::Id("vm-address")).await?;
    h.button("Full TOML").await?;
    let spec: toml::Value = toml::from_str(&h.value("vm-toml").await?)?;
    ensure!(
        spec["network"].get("address").is_none(),
        "TOML introduced an IPv4 address"
    );
    h.button("Guided setup").await?;
    h.button("Create VM").await?;
    h.absent(By::Css(".vm-editor-page")).await?;
    let vms = h.api("/v1/vms").await?;
    let vm = &vms[0];
    let id = vm["id"].as_str().context("VM id")?;
    ensure!(
        vm["spec"]["network"]["address"].is_null(),
        "VM saved an inactive IPv4 address"
    );
    open_vm_edit(h, id).await?;
    h.button("Network").await?;
    ensure!(
        h.value("vm-address6").await? == "fd30:6::11",
        "edit lost IPv6 address"
    );
    h.select_network("dual-stack").await?;
    wait_address(h, "vm-address", "192.0.2.2").await?;
    wait_address(h, "vm-address6", "fd30:7::2").await?;
    h.fill("vm-address6", "fd30:7::1234").await?;
    h.screenshot("dual-stack-vm-editor").await?;
    h.button("Save configuration").await?;
    h.absent(By::Css(".vm-editor-page")).await?;
    let vm = h.api(&format!("/v1/vms/{id}")).await?;
    ensure!(
        vm["spec"]["network"]["address"] == "192.0.2.2"
            && vm["spec"]["network"]["address6"] == "fd30:7::1234",
        "dual-stack edit lost one address family"
    );

    h.navigate("Services").await?;
    h.button("Create service map").await?;
    h.driver.refresh().await?;
    h.element(By::Css(".service-editor .form-index")).await?;
    h.absent(By::Css(
        ".form-index button[aria-controls='service-section-tls']",
    ))
    .await?;
    h.fill("service-name", "v6-service").await?;
    h.fill("service-address", "::1").await?;
    h.fill("service-route-name-0", "app").await?;
    h.select_value("service-route-vm-0", id).await?;
    h.click(By::Css(".service-route-family summary")).await?;
    h.select_value("service-route-family-0", "ipv6").await?;
    h.screenshot("ipv6-service-editor").await?;
    h.button("Create service map").await?;
    h.absent(By::Css(".service-editor")).await?;
    h.click(By::Css(".service-catalog-toggle")).await?;
    h.text("[::1]:8080").await?;
    h.button("Edit").await?;
    ensure!(
        h.value("service-route-family-0").await? == "ipv6",
        "service edit lost explicit IPv6 family"
    );
    h.button("Cancel").await?;
    Ok(())
}

async fn open_vm_edit(h: &Harness, id: &str) -> Result<()> {
    h.driver
        .execute(
            "history.pushState(null,'','/' + arguments[0]);window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!("vms/{id}/edit"))],
        )
        .await?;
    h.text("Edit virtual machine").await?;
    Ok(())
}

async fn wait_address(h: &Harness, field: &str, expected: &str) -> Result<()> {
    for _ in 0..50 {
        if h.value(field).await? == expected {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let actual: Value = json!(h.value(field).await?);
    anyhow::bail!("{field} expected {expected}, got {actual}")
}
