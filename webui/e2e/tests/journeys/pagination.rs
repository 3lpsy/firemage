use anyhow::{Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

const PAGER: &str = "nav[aria-label='Virtual machine pages']";

pub async fn pagination_size_reload(h: &Harness) -> Result<()> {
    for index in 1..=26 {
        h.client
            .post(format!("{}/v1/vms", h.url))
            .bearer_auth(&h.token)
            .json(&json!({"name": format!("reload-vm-{index:02}")}))
            .send()
            .await?
            .error_for_status()?;
    }
    h.login("admin").await?;
    row_count(h, 10).await?;
    for size in [25, 50, 10] {
        h.click(By::Css(format!("{PAGER} select option[value='{size}']")))
            .await?;
        row_count(h, size.min(26)).await?;
        h.wait_js(
            "localStorage.getItem('firemage.table-page-size')",
            &size.to_string(),
        )
        .await?;
        h.driver.refresh().await?;
        row_count(h, size.min(26)).await?;
        h.wait_js(
            "document.querySelector(\"nav[aria-label='Virtual machine pages'] select\")?.value",
            &size.to_string(),
        )
        .await?;
        let tab = h.driver.new_tab().await?;
        h.driver.switch_to_window(tab).await?;
        h.driver.goto(&h.url).await?;
        row_count(h, size.min(26)).await?;
        h.wait_js(
            "document.querySelector(\"nav[aria-label='Virtual machine pages'] select\")?.value",
            &size.to_string(),
        )
        .await?;
    }
    h.screenshot("pagination-size-after-reload").await?;
    Ok(())
}

pub async fn pagination_and_external_stop(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let vm: serde_json::Value = h
        .client
        .post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"name": "pagination-template"}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    h.driver
        .execute(include_str!("pagination_fixture.js"), vec![vm])
        .await?;
    h.navigate("Mounts").await?;
    h.navigate("Virtual machines").await?;
    row_count(h, 9).await?;
    h.absent(By::Css(PAGER)).await?;

    h.driver
        .execute("window.__paginationFixture.count=32", vec![])
        .await?;
    refresh(h).await?;
    row_count(h, 10).await?;
    responsive_catalog(h).await?;
    h.element(By::Css(PAGER)).await?;
    page(h, 2).await?;
    h.wait_js(
        "document.querySelector('.inventory tbody .table-link')?.textContent.trim()",
        "paged-vm-011",
    )
    .await?;
    h.fill("vm-search", "paged-vm-03").await?;
    row_count(h, 3).await?;
    h.wait_js(
        "document.querySelector('.table-page-range')?.textContent",
        "1 to 3 of 3",
    )
    .await?;
    current_page(h, 1).await?;
    h.element(By::Css(PAGER)).await?;
    h.fill("vm-search", "").await?;
    row_count(h, 10).await?;
    page(h, 2).await?;
    h.click(By::Css(format!("{PAGER} select option[value='25']")))
        .await?;
    row_count(h, 25).await?;
    current_page(h, 1).await?;
    h.wait_js("localStorage.getItem('firemage.table-page-size')", "25")
        .await?;
    h.navigate("Mounts").await?;
    h.navigate("Virtual machines").await?;
    row_count(h, 25).await?;
    h.wait_js(
        "document.querySelector(\"nav[aria-label='Virtual machine pages'] select\")?.value",
        "25",
    )
    .await?;
    h.screenshot("pagination-filter-and-size").await?;

    h.vm_details("paged-vm-001").await?;
    h.element(By::Css("#vm-detail")).await?;
    h.driver
        .execute(
            "window.__detailNode=document.getElementById('vm-detail')",
            vec![],
        )
        .await?;
    page(h, 2).await?;
    row_count(h, 7).await?;
    detail_is_retained(h).await?;
    h.driver
        .execute("window.__paginationFixture.selectedError=true", vec![])
        .await?;
    refresh(h).await?;
    h.text("Temporary VM observation failure").await?;
    detail_is_retained(h).await?;
    current_page(h, 2).await?;
    h.screenshot("pagination-selected-vm-retained").await?;

    h.driver.execute("Object.assign(window.__paginationFixture,{selectedError:false,shutdown:'unconfirmed'})", vec![]).await?;
    refresh(h).await?;
    h.text("Shutdown delivery is unconfirmed. Waiting for the guest to exit.")
        .await?;
    h.element(By::Css(".status-shutting-down")).await?;
    let shutdown_controls = h.driver.execute(
        "const buttons=[...document.querySelectorAll('#vm-detail button')]; const off=['Pause','Resume','Shut down','Configure']; return buttons.every(b=>!off.includes(b.textContent.trim())||b.disabled)&&buttons.some(b=>b.textContent.trim()==='Force Stop'&&!b.disabled)", vec![],
    ).await?;
    ensure!(
        shutdown_controls.json() == &json!(true),
        "shutdown controls did not preserve Force Stop"
    );
    h.driver
        .execute("window.__paginationFixture.shutdown='accepted'", vec![])
        .await?;
    refresh(h).await?;
    h.text("Shutting down · Waiting for the guest to exit")
        .await?;
    h.driver
        .execute(
            "Object.assign(window.__paginationFixture,{vmState:'stopping',phase:'syncing-mounts'})",
            vec![],
        )
        .await?;
    refresh(h).await?;
    h.text("Stopping · Finishing mount synchronization").await?;
    h.absent(By::Css(".vm-shutdown-progress")).await?;
    detail_is_retained(h).await?;
    for label in ["Configure", "Delete VM"] {
        let button = h
            .visible_element(By::XPath(format!(
                "//*[@id='vm-detail']//button[normalize-space(.)='{label}']"
            )))
            .await?;
        ensure!(
            !button.is_enabled().await?,
            "{label} remained enabled while stopping"
        );
    }
    let controls = h.driver.execute(
        "const blocked=['Start','Prepare','Launch','Pause','Resume','Shut down','Force Stop']; return [...document.querySelectorAll('#vm-detail button')].every(button=>!blocked.includes(button.textContent.trim())||button.disabled)", vec![],
    ).await?;
    ensure!(
        controls.json() == &json!(true),
        "an incompatible lifecycle action remained enabled"
    );
    h.driver
        .execute(
            "window.__paginationFixture.phase='stopping-process'",
            vec![],
        )
        .await?;
    // Let the normal inventory poll observe a stop initiated outside the browser.
    h.text("Stopping · Waiting for the VM process to exit")
        .await?;
    current_page(h, 2).await?;
    detail_is_retained(h).await?;
    h.screenshot("external-stop-phase").await?;
    h.driver
        .execute(
            "Object.assign(window.__paginationFixture,{vmState:'stopped',phase:null})",
            vec![],
        )
        .await?;
    refresh(h).await?;
    h.absent(By::Css(".vm-stop-progress")).await?;
    h.element(By::XPath(
        "//*[@id='vm-detail']//button[normalize-space(.)='Start']",
    ))
    .await?;
    h.wait_js("String(window.__paginationFixture.mutations)", "0")
        .await?;
    h.driver
        .execute("window.__paginationFixture.restore()", vec![])
        .await?;
    Ok(())
}

async fn refresh(h: &Harness) -> Result<()> {
    h.click(By::Css("button[aria-label='Refresh virtual machines']"))
        .await
}

async fn row_count(h: &Harness, count: usize) -> Result<()> {
    h.wait_js(
        "String(document.querySelectorAll('.inventory tbody > tr').length)",
        &count.to_string(),
    )
    .await
}

async fn current_page(h: &Harness, page: usize) -> Result<()> {
    h.wait_js("document.querySelector(\"nav[aria-label='Virtual machine pages'] [aria-current='page']\")?.textContent", &page.to_string()).await
}

async fn page(h: &Harness, page: usize) -> Result<()> {
    h.click(By::Css(format!("{PAGER} button[aria-label='Page {page}']")))
        .await?;
    current_page(h, page).await
}

async fn detail_is_retained(h: &Harness) -> Result<()> {
    h.wait_js(
        "String(document.getElementById('vm-detail')===window.__detailNode)",
        "true",
    )
    .await?;
    h.wait_js(
        "document.querySelector('#vm-detail h2')?.textContent.trim()",
        "paged-vm-001",
    )
    .await
}

// Resize the same paginated table; normal five-second polling may continue.
async fn responsive_catalog(h: &Harness) -> Result<()> {
    h.driver.execute("window.__catalogResize={table:document.querySelector('.inventory table'),rows:[...document.querySelectorAll('.inventory tbody > tr')],requests:window.__paginationFixture.requests.length,start:performance.now()}", vec![]).await?;
    for (width, height) in [(320, 640), (844, 390), (390, 500), (1440, 1000)] {
        h.phone_viewport(width, height).await?;
        h.assert_reflow("paginated-catalog").await?;
        row_count(h, 10).await?;
    }
    let observation = h.driver.execute("const before=window.__catalogResize, rows=[...document.querySelectorAll('.inventory tbody > tr')];return {requests:window.__paginationFixture.requests.length-before.requests,elapsed:performance.now()-before.start,tables:document.querySelectorAll('.inventory table').length,rows:rows.length,retained:document.querySelector('.inventory table')===before.table && rows.every((row,i)=>row===before.rows[i])}", vec![]).await?.convert::<serde_json::Value>()?;
    let requests = observation["requests"].as_u64().unwrap_or(u64::MAX);
    let poll_limit = (observation["elapsed"].as_f64().unwrap_or_default() / 5000.0).ceil() as u64;
    ensure!(
        requests <= poll_limit
            && observation["tables"] == 1
            && observation["rows"] == 10
            && observation["retained"] == true,
        "viewport changes duplicated catalog requests or rows: {observation}"
    );
    println!("Responsive catalog request and row counts: {observation}");
    Ok(())
}
