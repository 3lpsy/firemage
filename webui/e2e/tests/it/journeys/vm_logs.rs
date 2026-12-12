use crate::support::Harness;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

async fn route_query(h: &Harness) -> Result<String> {
    Ok(h.driver
        .current_url()
        .await?
        .query()
        .unwrap_or_default()
        .to_owned())
}

// A stopped VM's log: defaults, server-side filters kept in the query string, the live tail,
// expanding a line and Clear. The suite has no VMM, so the lines are the server's own events.
pub async fn vm_logs(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let vm: Value = h
        .client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"name":"logs-box"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let id = vm["id"].as_str().context("VM id")?.to_owned();
    h.driver.goto(format!("{}/vms/{id}/logs", h.url)).await?;
    h.wait_js(
        "document.querySelector('.vm-full-page > .sub-tab-bar > .tabs > .active')?.textContent.trim()",
        "VM Logs",
    )
    .await?;
    ensure!(
        h.value("vm-log-level").await? == "error",
        "default level is not Error"
    );
    h.text("No lines match.").await?;

    h.select_value("vm-log-level", "debug").await?;
    h.element(By::Css(".vm-log-line")).await?;
    h.wait_js("String(location.search.includes('level=debug'))", "true")
        .await?;

    // A VM update is logged against the VM and reaches the open view through the tail.
    let before = h
        .driver
        .execute(
            "return document.querySelectorAll('.vm-log-line').length",
            vec![],
        )
        .await?
        .convert::<u64>()?;
    let mut spec = h.api(&format!("/v1/vms/{id}")).await?["spec"].clone();
    spec["terminal"] = json!(true);
    h.client
        .put(format!("{}/v1/vms/{id}", h.url))
        .bearer_auth(&h.token)
        .json(&spec)
        .send()
        .await?
        .error_for_status()?;
    h.wait_js(
        &format!("String(document.querySelectorAll('.vm-log-line').length > {before})"),
        "true",
    )
    .await?;
    h.text("Following").await?;

    if let Ok(toggle) = h.driver.find(By::Css(".vm-log-chevron")).await {
        toggle.click().await?;
        h.element(By::Css(".vm-log-fields dt")).await?;
    }
    h.screenshot("vm-logs").await?;

    h.fill("vm-log-q", "no-such-line-anywhere").await?;
    h.text("No lines match.").await?;
    ensure!(
        route_query(h).await?.contains("q=no-such-line-anywhere"),
        "search missing from the query string"
    );
    h.driver.refresh().await?;
    ensure!(
        h.value("vm-log-q").await? == "no-such-line-anywhere",
        "search lost on reload"
    );
    ensure!(
        h.value("vm-log-level").await? == "debug",
        "level lost on reload"
    );
    h.fill("vm-log-q", "").await?;
    h.element(By::Css(".vm-log-line")).await?;

    h.button("Clear").await?;
    h.text("Serial output is kept.").await?;
    h.screenshot("vm-logs-clear").await?;
    h.modal_button("Clear logs").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    // The emptied log holds only the clear, its activity record and its request line.
    h.wait_js(
        "String(document.querySelectorAll('.vm-log-line').length <= 3)",
        "true",
    )
    .await?;
    h.text("vm log cleared").await?;

    h.button("Serial Output").await?;
    h.element(By::Css(".log-term-body pre.console")).await?;
    Ok(())
}
