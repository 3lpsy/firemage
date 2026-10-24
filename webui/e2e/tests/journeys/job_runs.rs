use anyhow::{Context, Result};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::{components::SelectElement, prelude::*};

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

fn invalid_tab(label: &str) -> String {
    format!(
        "//*[@role='dialog']//div[contains(@class,'sub-tab-bar')]//button[contains(@class,'invalid')][normalize-space(.)='{label}']"
    )
}

// No VMM in the browser suite (run rows are runtime/infra tested): type column and filter, badge,
// side panel run line, History empty state, tab sets per type and overrides dialog validation.
pub async fn job_runs(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    // A networked OCI Job shows every overrides tab, Command and Metadata included.
    h.client.post(format!("{}/v1/networks", h.url)).bearer_auth(&h.token)
        .json(&json!({"name":"job-net","subnet":"192.0.2.0/24","gateway":"192.0.2.1","policy":{"mode":"isolated"}}))
        .send().await?.error_for_status()?;
    let network = h.api("/v1/networks").await?[0]["id"]
        .as_str()
        .context("network id")?
        .to_owned();
    let job = create(
        h,
        json!({"name":"job-runner","kind":"job","rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":1024,"connection":{"route":{"mode":"direct"}}},
            "network":{"network":network,"address":"192.0.2.2","mac":"02:00:00:00:00:02"}}),
    )
    .await?;
    let persistent = create(h, json!({"name":"keep-box"})).await?;
    let vms = h.api("/v1/vms").await?;
    anyhow::ensure!(
        vms.as_array().context("VM list")?.iter().all(|vm| {
            (vm["id"] == job && vm["spec"]["kind"] == "job")
                || (vm["id"] == persistent && vm["spec"]["kind"] == "persistent")
        }),
        "stored specs lack an explicit kind"
    );
    h.navigate("Virtual machines").await?;
    h.text("Job").await?;
    h.text("Persistent").await?;
    let filter = h
        .element(By::Css("select[aria-label='Filter by type']"))
        .await?;
    SelectElement::new(&filter)
        .await?
        .select_by_value("job")
        .await?;
    h.absent(By::XPath(
        "//a[contains(@class,'table-link')][normalize-space()='keep-box']",
    ))
    .await?;
    h.element(By::XPath(
        "//a[contains(@class,'table-link')][normalize-space()='job-runner']",
    ))
    .await?;
    h.screenshot("vm-type-filter").await?;
    SelectElement::new(&filter)
        .await?
        .select_by_value("")
        .await?;
    h.vm_details("job-runner").await?;
    h.element(By::Css(".vm-detail .status-job")).await?;
    h.element(By::Css(".vm-detail [data-run-line]")).await?;
    h.text("No runs yet").await?;
    h.element(By::Css(format!(".vm-detail a[href='#vms/{job}/history']")))
        .await?;
    h.absent(By::XPath(
        "//aside[@id='vm-detail']//button[normalize-space()='Prepare']",
    ))
    .await?;
    h.screenshot("job-side-panel").await?;
    h.driver
        .goto(format!("{}#vms/{job}/history", h.url))
        .await?;
    h.element(By::Css(".vm-full-page .run-history")).await?;
    h.text("No runs yet. Start the Job to create its first run.")
        .await?;
    h.absent(By::XPath(
        "//div[contains(@class,'tabs')]//button[normalize-space()='Snapshots']",
    ))
    .await?;
    h.screenshot("job-history-empty").await?;
    h.button("Start with overrides").await?;
    h.element(By::Css("[role='dialog']")).await?;
    let mut tabs = Vec::new();
    for tab in h
        .driver
        .find_all(By::Css("[role='dialog'] .sub-tab-bar button"))
        .await?
    {
        tabs.push(tab.text().await?);
    }
    anyhow::ensure!(
        tabs == [
            "Userdata",
            "Environment",
            "Resources",
            "Command",
            "Metadata",
            "Network"
        ],
        "overrides tabs out of order: {tabs:?}"
    );
    h.fill("run-userdata", "# run override").await?;
    h.element(By::Css(
        "[role='dialog'] .syntax-editor .syntax-paint .tok-comment",
    ))
    .await?;
    h.screenshot("job-start-overrides-userdata").await?;
    h.modal_button("Environment").await?;
    h.screenshot("job-start-overrides-environment").await?;
    h.modal_button("Resources").await?;
    h.fill("run-vcpus", "0").await?;
    h.modal_button("Start run").await?;
    h.text("Use 1–32 vCPUs.").await?;
    h.element(By::XPath(invalid_tab("Resources"))).await?;
    h.screenshot("job-start-overrides-resources").await?;
    h.fill("run-vcpus", "2").await?;
    h.modal_button("Command").await?;
    h.fill("run-command", "not json").await?;
    h.modal_button("Start run").await?;
    h.text("Command override must be a JSON array of arguments.")
        .await?;
    h.element(By::XPath(invalid_tab("Command"))).await?;
    h.absent(By::XPath(invalid_tab("Resources"))).await?;
    h.screenshot("job-start-overrides-command").await?;
    h.modal_button("Metadata").await?;
    h.element(By::Id("run-metadata")).await?;
    h.screenshot("job-start-overrides-metadata").await?;
    h.driver
        .execute("document.querySelector('.modal-backdrop').click()", vec![])
        .await?;
    h.absent(By::Css("[role='dialog']")).await?;
    anyhow::ensure!(
        h.api(&format!("/v1/vms/{job}/runs")).await?["runs"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "an invalid overrides dialog started a run"
    );
    h.driver
        .goto(format!("{}#vms/{persistent}/overview", h.url))
        .await?;
    h.element(By::Css(".vm-full-page .status-persistent"))
        .await?;
    h.element(By::XPath(
        "//div[contains(@class,'tabs')]//button[normalize-space()='Snapshots']",
    ))
    .await?;
    h.absent(By::XPath(
        "//div[contains(@class,'tabs')]//button[normalize-space()='History']",
    ))
    .await?;
    h.absent(By::XPath(
        "//button[normalize-space()='Start with overrides']",
    ))
    .await?;
    Ok(())
}
