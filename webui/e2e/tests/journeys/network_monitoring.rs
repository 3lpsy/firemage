use anyhow::{Context, Result};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use std::time::Duration;
use thirtyfour::prelude::*;

const RUN: &str = "0f3c2a9e-6d41-4b8e-9a77-2c5e1d4f8b60";

async fn create(h: &Harness, spec: Value) -> Result<String> {
    let vm: Value = h
        .client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&spec)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(vm["id"].as_str().context("VM id")?.to_owned())
}

// Waits until the fixture recorded a request matching `method`, `path` and a `search` fragment.
async fn recorded(h: &Harness, method: &str, path: &str, search: &str) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let hit = h.driver.execute(
                "return window.__networkFetch.requests.some(r => r.method === arguments[0] && r.path === arguments[1] && r.search.includes(arguments[2]))",
                vec![json!(method), json!(path), json!(search)],
            ).await?;
            if hit.json() == &json!(true) {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .with_context(|| format!("no {method} {path} request with {search:?}"))??;
    Ok(())
}

async fn install(h: &Harness, vm: &str) -> Result<()> {
    h.driver
        .execute(
            include_str!("network_monitoring_fixture.js"),
            vec![json!(vm), json!(RUN)],
        )
        .await?;
    Ok(())
}

async fn uninstall(h: &Harness) -> Result<()> {
    h.driver
        .execute(
            "if (window.__networkFetch) { window.fetch = window.__networkFetch.original; delete window.__networkFetch; }",
            vec![],
        )
        .await?;
    Ok(())
}

// No VMM in the browser suite: populated rows and a live run come from the fetch fixture, while
// the spec round trip, Clear, the form and the empty state hit the real server.
pub async fn network_monitoring(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    h.client.post(format!("{}/v1/networks", h.url)).bearer_auth(&h.token)
        .json(&json!({"name":"mon-net","subnet":"192.0.2.0/24","gateway":"192.0.2.1","policy":{"mode":"isolated"}}))
        .send().await?.error_for_status()?;
    let network = h.api("/v1/networks").await?[0]["id"]
        .as_str()
        .context("network id")?
        .to_owned();
    // The form refuses to save a VM without a kernel, so the Job references the fixture one.
    h.client
        .put(format!("{}/v1/kernels/vmlinux", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"alias":"mon-linux"}))
        .send()
        .await?
        .error_for_status()?;
    let monitoring = json!({"network":true,"level":"metadata"});
    let job = create(
        h,
        json!({"name":"mon-job","kind":"job","kernel":{"kind":"kernel","name":"vmlinux"},
            "rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":1024},
            "network":{"network":network,"address":"192.0.2.2","mac":"02:00:00:00:00:02"},"monitoring":monitoring}),
    )
    .await?;
    let persistent = create(
        h,
        json!({"name":"mon-box","network":{"network":network,"address":"192.0.2.3","mac":"02:00:00:00:00:03"},"monitoring":monitoring}),
    )
    .await?;
    let vms = h.api("/v1/vms").await?;
    anyhow::ensure!(
        vms.as_array()
            .context("VM list")?
            .iter()
            .all(|vm| vm["spec"]["monitoring"] == monitoring),
        "stored specs lost monitoring: {vms}"
    );

    h.driver
        .goto(format!("{}#vms/{job}/network/proxy", h.url))
        .await?;
    h.element(By::Css(".vm-full-page .sub-tab-bar")).await?;
    let mut tabs = Vec::new();
    for tab in h
        .driver
        .find_all(By::Css(".vm-full-page .sub-tab-bar .tabs button"))
        .await?
    {
        tabs.push(tab.text().await?);
    }
    anyhow::ensure!(
        tabs == ["Flows", "Proxy", "Tunnels", "DNS"],
        "network sub tabs out of order: {tabs:?}"
    );
    install(h, &job).await?;
    h.element(By::Css("button[aria-label='Toggle request 1 details']"))
        .await?
        .click()
        .await?;
    h.text("<redacted>").await?;
    h.text("model.example.com").await?;
    h.select_value("network-verdict", "denied").await?;
    recorded(
        h,
        "GET",
        &format!("/v1/vms/{job}/network"),
        "verdict=denied",
    )
    .await?;
    h.absent(By::Css("button[aria-label='Toggle request 1 details']"))
        .await?;
    h.element(By::Css("button[aria-label='Toggle request 2 details']"))
        .await?;
    h.screenshot("network-proxy").await?;
    h.click(By::XPath(
        "//div[contains(@class,'sub-tab-bar')]//button[normalize-space(.)='Flows']",
    ))
    .await?;
    h.text("Sampling 1/4").await?;
    h.text("Capturing").await?;
    h.element(By::Css("a[download][href*='/network/pcap']"))
        .await?;
    h.screenshot("network-flows").await?;
    h.button("Clear").await?;
    h.modal_button("Clear history").await?;
    recorded(h, "POST", &format!("/v1/vms/{job}/network/clear"), "").await?;
    h.absent(By::Css("[role='dialog']")).await?;

    h.driver
        .goto(format!("{}#vms/{job}/history", h.url))
        .await?;
    h.element(By::XPath(
        "//table[contains(@class,'run-table')]//th[normalize-space(.)='NETWORK']",
    ))
    .await?;
    h.text("12408 / 4.1 MiB").await?;
    h.screenshot("network-history").await?;
    uninstall(h).await?;

    h.driver
        .goto(format!("{}#vms/{persistent}/network", h.url))
        .await?;
    h.text("This network is isolated").await?;
    h.screenshot("network-empty-isolated").await?;

    h.navigate("Networks").await?;
    install(h, &job).await?;
    h.vm_details("mon-net").await?;
    h.text("Traffic on mon-net").await?;
    h.text("db.internal").await?;
    h.text("318 denied packets").await?;
    h.screenshot("networks-traffic").await?;
    uninstall(h).await?;

    h.driver.goto(format!("{}#vms/{job}/edit", h.url)).await?;
    h.element(By::Css(".vm-editor-page")).await?;
    h.button("Network").await?;
    anyhow::ensure!(
        h.element(By::Id("vm-monitoring-metadata"))
            .await?
            .is_selected()
            .await?,
        "form did not load the stored monitoring level"
    );
    h.radio("vm-monitoring", "Metadata + pcap").await?;
    h.screenshot("network-form").await?;
    h.button("Save configuration").await?;
    h.absent(By::Css(".vm-editor-page")).await?;
    let saved = h.api(&format!("/v1/vms/{job}")).await?;
    anyhow::ensure!(
        saved["spec"]["monitoring"] == json!({"network":true,"level":"pcap"}),
        "form did not save the pcap level: {}",
        saved["spec"]["monitoring"]
    );

    h.driver
        .goto(format!("{}#vms/{job}/overview", h.url))
        .await?;
    h.button("Start with overrides").await?;
    h.modal_button("Network").await?;
    let radios = h
        .driver
        .find_all(By::Css("[role='dialog'] input[name='run-monitoring']"))
        .await?;
    anyhow::ensure!(radios.len() == 4, "expected four monitoring radios");
    anyhow::ensure!(
        radios[0].is_selected().await?,
        "overrides dialog does not default to the VM setting"
    );
    h.text("Nothing is sent unless you change it.").await?;
    h.screenshot("network-run-start").await?;
    h.driver
        .execute("document.querySelector('.modal-backdrop').click()", vec![])
        .await?;
    h.absent(By::Css("[role='dialog']")).await?;
    Ok(())
}
