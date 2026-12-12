use crate::support::Harness;
use anyhow::Result;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn verify(h: &Harness, vm: &str, run: &str) -> Result<()> {
    h.driver
        .execute("window.__networkFetch.failRuns=true", vec![])
        .await?;
    h.text("Run history unavailable (HTTP 503)").await?;
    anyhow::ensure!(
        h.value("run-picker").await? == run,
        "failed history lost the selected run"
    );
    h.absent(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Force Stop']",
    ))
    .await?;
    h.absent(By::XPath(
        "//*[@id='vm-detail']//*[contains(.,'No runs yet. Start the Job')]",
    ))
    .await?;
    let delete = h
        .visible_element(By::XPath(
            "//*[@id='vm-detail']//button[normalize-space(.)='Delete run']",
        ))
        .await?;
    anyhow::ensure!(
        !delete.is_enabled().await?,
        "unavailable scope allowed a mutation"
    );

    // A fresh historical page must also fail closed before it has any cached run list.
    h.driver.execute("history.pushState(null,'','/networks');window.dispatchEvent(new PopStateEvent('popstate'));", vec![]).await?;
    h.absent(By::Id("vm-detail")).await?;
    h.driver
        .execute(
            "history.pushState(null,'',`/vms/${arguments[0]}/runs/${arguments[1]}/network`);window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(vm), json!(run)],
        )
        .await?;
    h.text("Run history unavailable (HTTP 503)").await?;
    h.absent(By::Id("run-picker")).await?;
    h.absent(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Force Stop']",
    ))
    .await?;
    h.absent(By::XPath(
        "//*[@id='vm-detail']//*[contains(.,'No runs yet. Start the Job')]",
    ))
    .await?;
    h.driver
        .execute("window.__networkFetch.failRuns=false", vec![])
        .await?;
    h.absent(By::XPath(
        "//*[contains(@class,'notice') and contains(.,'Run history unavailable')]",
    ))
    .await?;
    anyhow::ensure!(
        h.value("run-picker").await? == run,
        "recovered history lost the route scope"
    );

    // Remount the completed run with paged responses; its Network view does not poll.
    h.driver.execute("window.__networkFetch.cursorPages=true; history.pushState(null,'',`/vms/${arguments[0]}/runs/${arguments[1]}/overview`); window.dispatchEvent(new PopStateEvent('popstate'));", vec![json!(vm), json!(run)]).await?;
    h.absent(By::Id("network-verdict")).await?;
    h.driver
        .execute(
            "history.pushState(null,'',`/vms/${arguments[0]}/runs/${arguments[1]}/network`);window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(vm), json!(run)],
        )
        .await?;
    h.text("page-one-0.example").await?;
    h.driver
        .execute("window.__networkFetch.failPage=true", vec![])
        .await?;
    h.click(page_button("Next")).await?;
    h.text("Network page unavailable (HTTP 503)").await?;
    let next = h.visible_element(page_button("Next")).await?;
    anyhow::ensure!(
        !next.is_enabled().await?,
        "failed page reused the previous cursor"
    );
    h.absent(By::XPath(
        "//*[@id='vm-detail']//*[text()='page-one-0.example']",
    ))
    .await?;
    h.driver
        .execute("window.__networkFetch.failPage=false", vec![])
        .await?;
    h.click(page_button("Previous")).await?;
    h.text("page-one-0.example").await?;
    h.click(page_button("Next")).await?;
    h.text("page-two.example").await?;
    h.element(By::XPath(
        "//nav[@aria-label='Event pages']//span[contains(.,'Page 2')]",
    ))
    .await?;
    h.driver
        .execute("window.__networkFetch.cursorPages=false", vec![])
        .await?;
    Ok(())
}

fn page_button(label: &str) -> By {
    By::XPath(format!(
        "//nav[@aria-label='Event pages']//button[normalize-space(.)='{label}']"
    ))
}
