use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::{extensions::cdp::ChromeDevTools, prelude::*};

const VIEWPORTS: &[(u32, u32)] = &[
    (320, 640),
    (390, 844),
    (768, 1000),
    (1440, 1000),
    (844, 390),
    (390, 500),
];

/// Check populated tables separately from forms: wide rows may scroll inside their container.
pub async fn table_view(h: &Harness, name: &str) -> Result<()> {
    let position = h
        .driver
        .execute("return [scrollX,scrollY]", vec![])
        .await?
        .convert::<Vec<f64>>()?;
    let result = table_viewports(h, name).await;
    let cdp = ChromeDevTools::new(h.driver.handle.clone());
    cdp.execute_cdp("Emulation.clearDeviceMetricsOverride")
        .await?;
    cdp.execute_cdp_with_params(
        "Emulation.setTouchEmulationEnabled",
        json!({"enabled":false}),
    )
    .await?;
    h.driver
        .execute(
            "scrollTo(arguments[0],arguments[1])",
            vec![json!(position[0]), json!(position[1])],
        )
        .await?;
    result
}

async fn table_viewports(h: &Harness, name: &str) -> Result<()> {
    for &(width, height) in VIEWPORTS {
        h.phone_viewport(width, height).await?;
        let label = format!("populated-{name}-{width}x{height}");
        h.assert_reflow(&label).await?;
        let clipped = h.driver.execute(r#"
            const errors=[];
            for (const table of document.querySelectorAll('main table')) {
                if(!table.getClientRects().length) continue;
                let box=table;
                while(box && !['auto','scroll'].includes(getComputedStyle(box).overflowX)) box=box.parentElement;
                if(!box) continue;
                const bounds=box.getBoundingClientRect();
                if(bounds.left < -1 || bounds.right > innerWidth+1) errors.push('table scroll container outside viewport');
                const old=box.scrollLeft;
                box.scrollLeft=box.scrollWidth;
                const row=[...table.querySelectorAll('tbody tr')].find(row=>!row.querySelector('td[colspan]'));
                const last=row?.lastElementChild;
                if(last && last.querySelector('button')) {
                    const r=last.getBoundingClientRect();
                    if(r.right > bounds.right+1 || r.left < bounds.left-1) errors.push('last-column actions unreachable');
                }
                box.scrollLeft=0;
                if(table.matches('.catalog-table')) {
                    for(const content of table.querySelectorAll(':scope > tbody > tr.mount-detail-row > td > section, :scope > tbody > tr.mount-detail-row > td > div')) {
                        const fold=content.getBoundingClientRect();
                        if(fold.left<bounds.left-1 || fold.right>bounds.right+1) errors.push('catalog fold content needs horizontal scrolling');
                        for(const action of content.querySelectorAll('button,a.button')) {
                            if(!action.getClientRects().length || action.closest('table')!==table) continue;
                            const r=action.getBoundingClientRect();
                            if(r.left<bounds.left-1 || r.right>bounds.right+1) errors.push('catalog fold action outside visible content');
                        }
                    }
                }
                box.scrollLeft=old;
            }
            return errors;
        "#, vec![]).await?.convert::<Vec<String>>()?;
        h.screenshot(&label).await?;
        let detail = h.driver.execute(
            "const fold=document.querySelector('main tr.mount-detail-row, main .net-table tr.detail'), table=document.querySelector('main table');const target=fold||table;if(target)target.scrollIntoView({block:'start'});return fold?'fold':table?'table':''",
            vec![],
        ).await?.convert::<String>()?;
        if !detail.is_empty() {
            h.screenshot(&format!("{label}-{detail}")).await?;
        }
        ensure!(clipped.is_empty(), "{label}: {clipped:?}");
    }
    Ok(())
}

pub async fn populated(h: &Harness, persistent: &str) -> Result<()> {
    guest_files(h, persistent).await?;
    network_and_history(h).await?;
    Ok(())
}

async fn guest_files(h: &Harness, id: &str) -> Result<()> {
    super::guest_files::install(h, id).await?;
    h.driver
        .execute("window.__guestFiles.stopped=true", vec![])
        .await?;
    h.driver.goto(format!("{}#vms/{id}/files", h.url)).await?;
    h.element(By::Css(".guest-file-table .guest-folder-link"))
        .await?
        .click()
        .await?;
    h.element(By::XPath(
        "//a[contains(@class,'guest-folder-link')][normalize-space()='nested']",
    ))
    .await?
    .click()
    .await?;
    h.text("résumé notes.txt").await?;
    table_view(h, "guest-files-nested").await?;
    h.phone_viewport(320, 640).await?;
    h.button("Directories").await?;
    h.element(By::Css(".tree-open .guest-directory-tree"))
        .await?;
    table_view(h, "guest-files-tree").await?;
    h.driver
        .execute(
            "window.fetch=window.__guestFiles.original;delete window.__guestFiles",
            vec![],
        )
        .await?;
    Ok(())
}

async fn network_and_history(h: &Harness) -> Result<()> {
    let vm: Value = h.client.post(format!("{}/v1/vms", h.url)).bearer_auth(&h.token)
        .json(&json!({"name":"responsive-job","kind":"job","kernel":{"kind":"kernel","name":"vmlinux"},
            "rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":1024,"connection":{"route":{"mode":"direct"}}},
            "environment":{"REGION":"west"},"userdata":"#!/bin/sh\necho ready\n"}))
        .send().await?.error_for_status()?.json().await?;
    let id = vm["id"].as_str().context("responsive Job id")?;
    h.driver
        .execute(
            include_str!("network_monitoring_fixture.js"),
            vec![
                json!(id),
                json!("0f3c2a9e-6d41-4b8e-9a77-2c5e1d4f8b60"),
                json!("1a7d4e02-93c5-4f1b-8e60-5b2f9c7d3a11"),
            ],
        )
        .await?;
    for (tab, marker) in [
        ("network", "Sampling 1/4"),
        ("network/proxy", "model.example.com"),
        ("network/tunnels", "db.internal:5432"),
        ("network/dns", "REFUSED"),
        ("history", "120.0 MiB"),
    ] {
        h.driver.goto(format!("{}#vms/{id}/{tab}", h.url)).await?;
        h.text(marker).await?;
        if tab == "network/proxy" {
            let toggle = h
                .element(By::Css("button[aria-label='Toggle request 1 details']"))
                .await?;
            ensure!(h.driver.execute("return arguments[0].closest('td')===arguments[0].closest('tr').lastElementChild", vec![toggle.to_json()?]).await?.convert::<bool>()?, "network fold chevron is not the last column");
            toggle.click().await?;
            h.text("<redacted>").await?;
            h.wait_js("document.querySelector('button[aria-label=\"Toggle request 1 details\"]').getAttribute('aria-expanded')", "true").await?;
        }
        table_view(h, &format!("job-{}", tab.replace('/', "-"))).await?;
        if tab == "history" {
            disk_usage(h).await?;
        }
    }
    h.driver
        .execute(
            "window.fetch=window.__networkFetch.original;delete window.__networkFetch",
            vec![],
        )
        .await?;
    h.driver.goto(format!("{}#vms", h.url)).await?;
    h.element(By::Css("main h1")).await?;
    h.driver
        .goto(format!("{}#vms/{id}/overview", h.url))
        .await?;
    h.button("Start with overrides").await?;
    for tab in ["Userdata", "Environment", "Resources", "Command"] {
        h.modal_button(tab).await?;
        if tab == "Environment" {
            h.modal_button("+ Add variable").await?;
            h.fill("run-env-name-0", "APPLICATION_REGION").await?;
            h.fill("run-env-value-0-literal", "west").await?;
        }
        super::responsive_forms::check(h, &format!("job-overrides-{}", tab.to_lowercase())).await?;
    }
    h.modal_button("Cancel").await?;
    Ok(())
}

async fn disk_usage(h: &Harness) -> Result<()> {
    h.click(By::Css("button[aria-label='About Disk usage for run #1']"))
        .await?;
    h.element(By::Css("[role=dialog]")).await?;
    h.text("This filesystem cannot report the sharing breakdown reliably.")
        .await?;
    super::responsive_forms::check(h, "job-disk-usage").await?;
    h.driver
        .action_chain()
        .send_keys(Key::Escape)
        .perform()
        .await?;
    h.absent(By::Css("[role=dialog]")).await?;
    Ok(())
}
