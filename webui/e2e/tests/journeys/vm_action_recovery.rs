use anyhow::Result;
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn vm_action_recovery(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let vm: serde_json::Value = h
        .client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"name":"action-recovery"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    h.driver
        .execute(include_str!("vm_action_recovery_fixture.js"), vec![vm])
        .await?;
    h.click(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Start']",
    ))
    .await?;
    h.text("Connection interrupted. The action may have completed. Checking the VM state.")
        .await?;
    h.absent(By::XPath(
        "//*[contains(@class,'notice') and contains(.,'TypeError')]",
    ))
    .await?;
    h.driver
        .execute("window.__actionRecovery.vmState='running'", vec![])
        .await?;
    h.element(By::Css("#vm-detail .status-running")).await?;
    h.absent(By::XPath("//*[@id='vm-detail']//*[contains(@class,'notice') and contains(.,'Connection interrupted')]")).await?;
    h.wait_js("String(window.__actionRecovery.mutations)", "1")
        .await?;

    h.driver.execute("window.__retainedVmDetail=document.getElementById('vm-detail'); window.__actionRecovery.failReads=true", vec![]).await?;
    h.text("Connection to Firemage was interrupted. Check the current state before retrying.")
        .await?;
    h.wait_js(
        "String(document.getElementById('vm-detail') === window.__retainedVmDetail)",
        "true",
    )
    .await?;
    h.driver
        .execute("window.__actionRecovery.failReads=false", vec![])
        .await?;
    h.absent(By::XPath(
        "//*[contains(@class,'notice') and contains(.,'Connection to Firemage')]",
    ))
    .await?;

    h.driver
        .execute("window.__actionRecovery.rejectAction=true", vec![])
        .await?;
    h.click(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Pause']",
    ))
    .await?;
    h.text("Lifecycle action rejected by server (HTTP 400)")
        .await?;
    h.element(By::Css("#vm-detail .status-paused")).await?;
    h.text("Lifecycle action rejected by server (HTTP 400)")
        .await?;
    h.wait_js("String(window.__actionRecovery.mutations)", "2")
        .await?;
    h.screenshot("vm-action-network-recovery").await?;

    h.driver.execute("Object.assign(window.__actionRecovery, {rejectAction:false, holdRefresh:true, vmState:'stopped'})", vec![]).await?;
    h.element(By::Css("#vm-detail .status-stopped")).await?;
    h.click(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Start']",
    ))
    .await?;
    h.wait_js("String(window.__actionRecovery.mutations)", "3")
        .await?;
    h.element(By::Css("#vm-detail .status-starting")).await?;
    h.wait_js("String([...document.querySelectorAll('#vm-detail button')].some(button => button.textContent.trim() === 'Force Stop' && !button.disabled))", "true").await?;
    h.click(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Force Stop']",
    ))
    .await?;
    h.modal_button("Stop VM").await?;
    h.element(By::Css("#vm-detail .status-stopped")).await?;
    h.wait_js("String(window.__actionRecovery.mutations)", "4")
        .await?;
    h.driver
        .execute("window.__actionRecovery.finishRefresh()", vec![])
        .await?;
    h.wait_js("String(window.__actionRecovery.lateReplies)", "1")
        .await?;
    h.wait_js("String(window.__actionRecovery.lateBodies)", "1")
        .await?;
    h.absent(By::XPath("//*[@id='vm-detail']//*[contains(@class,'notice') and contains(.,'asset refresh cancelled')]")).await?;
    h.element(By::Css("#vm-detail .status-stopped")).await?;
    h.wait_js("String([...document.querySelectorAll('#vm-detail button')].some(button => button.textContent.trim() === 'Start' && !button.disabled))", "true").await?;
    h.screenshot("vm-asset-refresh-cancelled").await?;
    h.driver
        .execute("window.__actionRecovery.job=true", vec![])
        .await?;
    h.button("Start with overrides").await?;
    h.modal_button("Start run").await?;
    h.wait_js("String(window.__actionRecovery.mutations)", "5")
        .await?;
    h.wait_js("String([...document.querySelectorAll('[role=dialog] button')].some(button => button.textContent.trim() === 'Force Stop' && !button.disabled))", "true").await?;
    h.modal_button("Force Stop").await?;
    h.absent(By::Css("[role=dialog]")).await?;
    h.wait_js("String(window.__actionRecovery.mutations)", "6")
        .await?;
    h.element(By::Css("#vm-detail .status-stopped")).await?;
    h.driver
        .execute("window.__actionRecovery.finishRefresh()", vec![])
        .await?;
    h.wait_js("String(window.__actionRecovery.lateReplies)", "2")
        .await?;
    h.absent(By::XPath("//*[@id='vm-detail']//*[contains(@class,'notice') and contains(.,'asset refresh cancelled')]")).await?;
    h.element(By::Css("#vm-detail .status-stopped")).await?;
    h.button("Start with overrides").await?;
    h.modal_button("Cancel").await?;
    h.absent(By::Css("[role=dialog]")).await?;
    h.screenshot("job-asset-refresh-cancelled").await?;
    h.driver
        .execute("window.__actionRecovery.restore()", vec![])
        .await?;
    Ok(())
}
