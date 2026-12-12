use crate::support::Harness;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn services(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let footer_visible = h.driver.execute(
        "return document.querySelector('.sidebar-bottom').getBoundingClientRect().bottom <= window.innerHeight",
        vec![],
    ).await?;
    ensure!(
        footer_visible.json() == &json!(true),
        "sidebar footer is clipped"
    );
    let network: Value = h.client.post(format!("{}/v1/networks",h.url)).bearer_auth(&h.token).json(&json!({"name":"service-net","subnet":"192.0.2.0/24","gateway":"192.0.2.1","policy":{"mode":"isolated"}})).send().await?.error_for_status()?.json().await?;
    let vm:Value=h.client.post(format!("{}/v1/vms",h.url)).bearer_auth(&h.token).json(&json!({"name":"service-job","kind":"persistent","network":{"network":network["id"],"address":"192.0.2.2","mac":"02:00:00:00:00:02"},"kernel":{"kind":"kernel","name":"vmlinux"},"rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":1024,"connection":{"route":{"mode":"direct"}}}})).send().await?.error_for_status()?.json().await?;
    for name in ["public-cert", "public-key", "guest-ca"] {
        h.client
            .put(format!("{}/v1/secrets/{name}", h.url))
            .bearer_auth(&h.token)
            .json(&json!({"value":"fixture"}))
            .send()
            .await?
            .error_for_status()?;
    }
    h.driver
        .execute(include_str!("services_fixture.js"), vec![vm.clone()])
        .await?;
    h.navigate("Services").await?;
    h.button("Create service map").await?;
    ensure!(
        fragment(h).await? == "services/new",
        "service map creation is not addressable"
    );
    h.absent(By::Css(TLS_INDEX)).await?;
    ensure!(
        !h.element(By::Id("service-enabled"))
            .await?
            .is_selected()
            .await?,
        "new service enabled by default"
    );
    h.click(By::Id("service-enabled")).await?;
    h.fill("service-name", "web-services").await?;
    h.select_value("service-protocol", "https").await?;
    h.element(By::Css(TLS_INDEX)).await?;
    h.fill("service-port", "8443").await?;
    h.fill(
        "service-cert-hosts-0",
        "app.example.com, second.example.com",
    )
    .await?;
    h.select_value("service-cert-0", "public-cert").await?;
    h.select_value("service-key-0", "public-key").await?;
    h.fill("service-route-name-0", "app").await?;
    h.fill(
        "service-route-hosts-0",
        "app.example.com, second.example.com",
    )
    .await?;
    h.select_value("service-route-vm-0", vm["id"].as_str().context("VM id")?)
        .await?;
    h.select_value("service-route-transport-0", "ca").await?;
    h.fill("service-route-server-name-0", "guest.example.com")
        .await?;
    h.select_value("service-route-ca-0", "guest-ca").await?;
    h.click(By::Id("service-route-websocket-0")).await?;
    h.click(By::Id("service-monitoring-enabled")).await?;
    h.element(By::Id("service-section-routes"))
        .await?
        .scroll_into_view()
        .await?;
    super::responsive_forms::check(h, "service-create-https").await?;
    h.screenshot("services-editor-desktop").await?;
    h.driver.set_window_rect(0, 0, 760, 1000).await?;
    let geometry=h.driver.execute("return [...document.querySelectorAll('.service-route input,.service-route select')].every(e=>{const r=e.getBoundingClientRect(),p=e.closest('.service-route').getBoundingClientRect();return r.left>=p.left&&r.right<=p.right+1})",vec![]).await?;
    ensure!(
        geometry.json() == &json!(true),
        "service controls overflow narrow layout"
    );
    h.screenshot("services-editor-narrow").await?;
    h.driver.set_window_rect(0, 0, 1440, 1000).await?;
    h.button("Create service map").await?;
    h.text("web-services").await?;
    let saved = h
        .driver
        .execute("return window.__servicesFetch.maps[0]", vec![])
        .await?;
    let saved = saved.json();
    ensure!(
        saved["definition"]["routes"][0]["websocket"] == true
            && saved["definition"]["listener"]["tls"]["identities"][0]["certificate"]["secret"]
                == "public-cert",
        "TLS and WebSocket settings were not saved"
    );
    h.click(By::Css(".service-catalog-toggle")).await?;
    h.text("Waiting for VM").await?;
    let columns_aligned = h.driver.execute(r#"
        const table=document.querySelector('.service-table-scroll > table');
        const headers=[...table.querySelectorAll(':scope > thead > tr > th')];
        const cells=[...table.querySelectorAll(':scope > tbody > tr:first-child > td')];
        return headers.length===6 && cells.length===headers.length && headers.every((header,index)=>{
            const a=header.getBoundingClientRect(),b=cells[index].getBoundingClientRect();
            return Math.abs(a.x-b.x)<1 && Math.abs(a.width-b.width)<1;
        });
    "#, vec![]).await?;
    ensure!(
        columns_aligned.json() == &json!(true),
        "service table headers and cells are misaligned"
    );
    h.screenshot("services-catalog-desktop").await?;
    h.button("Edit").await?;
    ensure!(
        h.value("service-route-ca-0").await? == "guest-ca",
        "edit lost custom CA"
    );
    ensure!(
        fragment(h).await? == format!("services/{}/edit", saved["id"].as_str().context("map id")?),
        "service map editing is not addressable"
    );
    super::responsive_forms::check(h, "service-edit").await?;
    for id in ["service-route-hosts-0", "service-cert-hosts-0"] {
        let input = h.element(By::Id(id)).await?;
        input.send_keys(Key::End).await?;
        input.send_keys(", third.example.com").await?;
    }
    h.button("Save service map").await?;
    h.absent(By::Css(".service-editor")).await?;
    let edited = h
        .driver
        .execute("return window.__servicesFetch.maps[0].definition", vec![])
        .await?;
    let hosts = json!(["app.example.com", "second.example.com", "third.example.com"]);
    ensure!(
        edited.json()["routes"][0]["hostnames"] == hosts,
        "editing lost route hostnames"
    );
    ensure!(
        edited.json()["listener"]["tls"]["identities"][0]["hostnames"] == hosts,
        "editing lost TLS identity hostnames"
    );
    h.click(By::LinkText("View traffic")).await?;
    ensure!(
        fragment(h).await? == format!("services/{}/traffic", saved["id"].as_str().unwrap()),
        "traffic did not open its own route"
    );
    h.select_value("service-traffic-protocol", "websocket")
        .await?;
    h.click(By::Css(".service-traffic tbody button")).await?;
    h.text("4.0 KiB").await?;
    h.text("8.0 KiB").await?;
    let export = h
        .element(By::Css("a[download='service-events.jsonl']"))
        .await?
        .attr("href")
        .await?
        .unwrap_or_default();
    ensure!(
        export.contains("protocol=websocket"),
        "export lost protocol filter"
    );
    h.screenshot("services-traffic-desktop").await?;
    h.driver
        .execute("window.__servicesFetch.closed=true", vec![])
        .await?;
    h.text("Peer disconnected").await?;
    h.driver
        .execute(
            "history.pushState(null,'','/' + arguments[0]);window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!(
                "vms/{}/network/service",
                vm["id"].as_str().unwrap()
            ))],
        )
        .await?;
    h.text("Inbound traffic").await?;
    h.click(By::Css(".service-traffic tbody button")).await?;
    h.text("Peer disconnected").await?;
    let scoped = h.driver.execute("return window.__servicesFetch.requests.some(r=>r.path===`/v1/vms/${window.__servicesFetch.vm.id}/services/events` && new URLSearchParams(r.search).get('vm')===window.__servicesFetch.vm.id)", vec![]).await?;
    ensure!(
        scoped.json() == &json!(true),
        "VM Service tab did not scope traffic to its VM"
    );
    h.screenshot("vm-network-service").await?;
    h.driver
        .execute(
            "history.pushState(null,'','/' + arguments[0]);window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![json!(format!("vms/{}/edit", vm["id"].as_str().unwrap()))],
        )
        .await?;
    h.text("Edit virtual machine").await?;
    h.loaded().await?;
    h.button("+ Attach service").await?;
    h.select_value(
        "service-map-choice-0",
        saved["id"].as_str().context("map id")?,
    )
    .await?;
    h.select_value(
        "service-route-choice-0",
        saved["definition"]["routes"][0]["id"]
            .as_str()
            .context("route id")?,
    )
    .await?;
    h.element(By::Id("service-map-choice-0"))
        .await?
        .scroll_into_view()
        .await?;
    let alignment = h.driver.execute("const a=document.querySelector('#service-map-choice-0').getBoundingClientRect(),b=document.querySelector('#service-route-choice-0').getBoundingClientRect(),x=document.querySelector('button[aria-label=\"Detach service 1\"]').getBoundingClientRect();return Math.abs(a.top-b.top)<2&&x.bottom<=b.top+1",vec![]).await?;
    ensure!(
        alignment.json() == &json!(true),
        "service selectors or detach control are misaligned"
    );
    super::responsive_forms::check(h, "service-vm-attachment").await?;
    h.screenshot("services-vm-attachments").await?;
    h.button("Full TOML").await?;
    ensure!(
        h.value("vm-toml").await?.contains("service_map_id"),
        "guided service attachments lost in TOML"
    );
    h.button("Guided setup").await?;
    ensure!(
        h.value("service-route-choice-0").await?
            == saved["definition"]["routes"][0]["id"].as_str().unwrap(),
        "TOML lost selected service route"
    );
    h.click(By::Css("button[aria-label='Detach service 1']"))
        .await?;
    h.absent(By::Id("service-map-choice-0")).await?;
    dialog_enter(h).await
}

const TLS_INDEX: &str = ".form-index button[aria-controls='service-section-tls']";

async fn fragment(h: &Harness) -> Result<String> {
    Ok(h.driver
        .current_url()
        .await?
        .path()
        .trim_start_matches('/')
        .to_owned())
}

// The VM form's dialog sits inside the VM <form>: Enter submits only the dialog.
async fn dialog_enter(h: &Harness) -> Result<()> {
    h.button("Create service map").await?;
    h.element(By::Css("[role='dialog'] .service-editor"))
        .await?;
    h.element(By::Id("service-name"))
        .await?
        .send_keys(Key::Enter)
        .await?;
    h.element(By::Css("[role='dialog'] .service-editor [role='alert']"))
        .await?;
    let put = h.driver.execute(
        "return window.__servicesFetch.requests.some(r => r.method === 'PUT' && r.path.startsWith('/v1/vms/'))",
        vec![],
    ).await?;
    ensure!(
        put.json() == &json!(false),
        "Enter in the dialog submitted the VM form"
    );
    h.fill("service-name", "dialog-map").await?;
    h.fill("service-route-name-0", "dialog").await?;
    super::responsive_forms::check(h, "service-create-dialog").await?;
    h.modal_button("Create service map").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    let created = h
        .driver
        .execute(
            "return window.__servicesFetch.maps.find(map => map.definition.alias === 'dialog-map')",
            vec![],
        )
        .await?;
    let created = created.json();
    ensure!(
        h.value("service-map-choice-0").await?
            == created["id"].as_str().context("dialog map id")?
            && h.value("service-route-choice-0").await?
                == created["definition"]["routes"][0]["id"]
                    .as_str()
                    .context("dialog route id")?,
        "the dialog's map is not selected in the attachment row"
    );
    Ok(())
}
