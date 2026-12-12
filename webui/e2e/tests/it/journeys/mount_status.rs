use crate::support::Harness;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn stable_status(h: &Harness, vm: &Value) -> Result<()> {
    h.driver
        .execute(include_str!("mount_status_fixture.js"), vec![vm.clone()])
        .await?;
    h.navigate("Virtual machines").await?;
    let id = vm["id"].as_str().unwrap();
    h.driver
        .execute(
            "history.pushState(null,'','/' + arguments[0]);window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!("vms/{id}/storage/mounts"))],
        )
        .await?;
    h.text("Ready").await?;
    let headers = h.driver.execute(
        "return [...document.querySelectorAll('.vm-attached-files thead th')].map(cell=>cell.textContent.trim())",
        vec![],
    ).await?;
    ensure!(
        headers.json() == &json!(["Mount", "Source", "Destination", "Last sync", "Status", ""]),
        "unexpected VM mount columns: {}",
        headers.json()
    );
    h.absent(By::Css(".vm-attached-files .mount-detail-row"))
        .await?;
    super::mounts::expand(h, "shared-files-newer").await?;
    for label in ["Direction", "Boot", "UID:GID", "Guest permissions"] {
        h.element(By::XPath(format!(
            "//tr[contains(@class,'mount-detail-row')]//dt[normalize-space(.)='{label}']"
        )))
        .await?;
    }
    h.absent(By::Css(".vm-attached-files .mount-issues"))
        .await?;
    super::responsive_vm::table_view(h, "mount-diagnostics-fold").await?;
    h.driver
        .execute("window.__mountStatusFixture.observe()", vec![])
        .await?;
    tokio::time::sleep(std::time::Duration::from_secs(7)).await;
    let stable = h
        .driver
        .execute("return window.__mountStatusFixture.stable()", vec![])
        .await?;
    ensure!(
        stable.json() == &json!(true),
        "routine polling changed status, geometry, fold or focus: {}",
        stable.json()
    );
    h.screenshot("mount-status-stable").await?;

    h.driver
        .execute(
            "Object.assign(window.__mountStatusFixture,{mode:'failed',retained:true})",
            vec![],
        )
        .await?;
    h.text("Permission denied reading sample.txt.").await?;
    h.element(By::Css(".vm-attached-files .mount-issue-icon"))
        .await?;
    failed_poll_keeps_last_sync(h, ".vm-attached-files", 3).await?;
    h.text("Mount binding is unavailable.").await?;
    h.driver
        .execute("window.__mountStatusFixture.mode='retrying'", vec![])
        .await?;
    h.text("Retrying").await?;
    h.text("Permission denied reading sample.txt.").await?;
    h.element(By::Css(".vm-attached-files .mount-issue-icon"))
        .await?;
    h.wait_js(
        "document.querySelector('.vm-attached-files .mount-chevron').getAttribute('aria-expanded')",
        "true",
    )
    .await?;
    h.screenshot("mount-retained-file-issue").await?;

    h.driver
        .execute("window.__mountStatusFixture.diagnosticsError=true", vec![])
        .await?;
    h.element(By::XPath("//tr[contains(@class,'mount-detail-row')]//*[contains(text(),'Temporary mount diagnostics failure')]" )).await?;
    h.text("Permission denied reading sample.txt.").await?;
    h.wait_js(
        "document.querySelector('.vm-attached-files .mount-chevron').getAttribute('aria-expanded')",
        "true",
    )
    .await?;
    h.driver
        .execute("Object.assign(window.__mountStatusFixture,{mode:'idle',resolved:true,diagnosticsError:false})", vec![])
        .await?;
    h.text("Ready").await?;
    h.absent(By::Css(".vm-attached-files .mount-issues"))
        .await?;
    h.absent(By::Css(".vm-attached-files .mount-issue-icon"))
        .await?;

    h.driver
        .execute(
            "Object.assign(window.__mountStatusFixture,{mode:'transfer',resolved:false})",
            vec![],
        )
        .await?;
    h.text("Syncing (25%)").await?;
    h.navigate("Mounts").await?;
    let row = "//tr[td/strong[normalize-space(.)='shared-files-newer']]";
    h.element(By::XPath(format!(
        "{row}//span[normalize-space(.)='Syncing']"
    )))
    .await?;
    let text = h.element(By::XPath(row)).await?.text().await?;
    ensure!(
        !text.contains('%'),
        "global mount status has an aggregate percentage"
    );
    super::mounts::expand(h, "shared-files-newer").await?;
    h.text("Permission denied reading sample.txt.").await?;
    failed_poll_keeps_last_sync(h, ".mount-detail", 2).await?;
    let order = h.driver.execute(
        "const buttons=[...document.querySelectorAll('.mount-detail .heading button')]; const grant=buttons.find(b=>b.textContent.trim()==='Grant access'), edit=buttons.find(b=>b.textContent.trim()==='Edit'); return !!grant&&!!edit&&grant.getBoundingClientRect().left<edit.getBoundingClientRect().left",
        vec![],
    ).await?;
    ensure!(
        order.json() == &json!(true),
        "Grant access must appear to the left of Edit"
    );
    h.driver
        .execute(
            "window.__catalogFold=document.querySelector('.mount-detail'); window.__mountStatusFixture.diagnosticsError=true",
            vec![],
        )
        .await?;
    h.element(By::XPath("//section[contains(@class,'mount-detail')]//*[contains(text(),'Temporary mount diagnostics failure')]"))
        .await?;
    h.text("Permission denied reading sample.txt.").await?;
    h.wait_js(
        "String(document.querySelector('.mount-detail')===window.__catalogFold)",
        "true",
    )
    .await?;
    h.driver
        .execute(
            "Object.assign(window.__mountStatusFixture,{mode:'idle',resolved:true,diagnosticsError:false})",
            vec![],
        )
        .await?;
    h.element(By::XPath(format!(
        "{row}//span[normalize-space(.)='Ready']"
    )))
    .await?;
    h.absent(By::Css(".mount-detail .mount-issues")).await?;
    h.absent(By::XPath(format!("{row}//*[@class='mount-issue-icon']")))
        .await?;
    h.wait_js(
        "document.querySelector('.mount-chevron[aria-expanded=\"true\"]') ? 'open' : 'closed'",
        "open",
    )
    .await?;
    h.screenshot("mount-catalog-fold").await?;
    h.driver
        .execute("window.__mountStatusFixture.restore()", vec![])
        .await?;
    Ok(())
}

async fn failed_poll_keeps_last_sync(h: &Harness, scope: &str, column: usize) -> Result<()> {
    h.driver.execute(
        "const scope=document.querySelector(arguments[0]); window.__lastSync=scope.querySelector('tbody>tr').children[arguments[1]].textContent; window.__lastSyncFold=scope.querySelector('.mount-detail-row')||scope; window.__mountStatusFixture.statusError=true;",
        vec![json!(scope), json!(column)],
    ).await?;
    h.element(By::XPath(format!(
        "//*[contains(@class,'{}')]//*[contains(text(),'Temporary mount status failure')]",
        scope.trim_start_matches('.')
    )))
    .await?;
    let retained = h.driver.execute(
        "const scope=document.querySelector(arguments[0]), row=scope.querySelector('tbody>tr'); return row.children[arguments[1]].textContent===window.__lastSync && window.__lastSync!=='Not completed' && row.querySelector('.mount-status').textContent.includes('Unavailable') && !!row.querySelector('.mount-issue-icon') && scope.querySelector('.mount-retry button').disabled && (scope.querySelector('.mount-detail-row')||scope)===window.__lastSyncFold;",
        vec![json!(scope), json!(column)],
    ).await?;
    ensure!(
        retained.json() == &json!(true),
        "failed status polling lost the timestamp/fold or left retry enabled: {}",
        retained.json()
    );
    h.driver
        .execute("window.__mountStatusFixture.statusError=false", vec![])
        .await?;
    h.wait_js(
        &format!("document.querySelector('{scope} tbody>tr .mount-status').textContent.includes('Unavailable') ? 'unavailable' : 'available'"),
        "available",
    ).await?;
    Ok(())
}
