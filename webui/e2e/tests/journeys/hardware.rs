use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn hardware(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let network: Value = h.client.post(format!("{}/v1/networks", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"name":"hardware-net","subnet":"192.0.2.0/24","gateway":"192.0.2.1","policy":{"mode":"isolated"}}))
        .send().await?.error_for_status()?.json().await?;
    let vm: Value = h.client.post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"name":"device-lab","network":{"network":network["id"],"address":"192.0.2.2","mac":"02:00:00:00:00:02"},"kernel":{"kind":"kernel","name":"vmlinux"},"rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":1024,"connection":{"route":{"mode":"direct"}}}}))
        .send().await?.error_for_status()?.json().await?;
    let vm_id = vm["id"].as_str().context("VM id")?;
    let raw_vm: Value = h.client.post(format!("{}/v1/vms", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"name":"raw-device-lab","kernel":{"kind":"kernel","name":"vmlinux"},"rootfs":{"kind":"oci","image":"alpine:3.22","size_mib":1024,"connection":{"route":{"mode":"direct"}}}}))
        .send().await?.error_for_status()?.json().await?;
    h.driver
        .execute(
            include_str!("hardware_fixture.js"),
            vec![vm.clone(), raw_vm.clone()],
        )
        .await?;
    h.navigate("Hardware").await?;
    // Raw USB is the default tab; usbmuxd observations appear only on their own tab.
    h.text("Connect a USB device to the host, then refresh.")
        .await?;
    h.button("usbmuxd").await?;
    h.text("usbmuxd device").await?;
    h.fill(
        "hardware-alias-00000000-0000-4000-8000-000000000001",
        "dev-usb",
    )
    .await?;
    h.button("Enroll device").await?;
    h.text("dev-usb").await?;
    h.absent(By::Id(
        "hardware-alias-00000000-0000-4000-8000-000000000001",
    ))
    .await?;
    h.screenshot("hardware-usbmuxd").await?;
    h.click(By::Css(".hardware-table a.button")).await?;
    h.text("Grant hardware access").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.select_value("hardware-vm", vm_id).await?;
    h.text("Allows control of this device and access to its pairing credentials.")
        .await?;
    h.text("Applies on next start.").await?;
    super::responsive_forms::check(h, "hardware-usbmuxd-grant").await?;
    h.screenshot("hardware-grant-desktop").await?;
    h.driver.set_window_rect(0, 0, 760, 1000).await?;
    let geometry = h.driver.execute("const p=document.querySelector('.hardware-editor').getBoundingClientRect();return [...document.querySelectorAll('.hardware-editor select')].every(e=>{const r=e.getBoundingClientRect();return r.left>=p.left&&r.right<=p.right+1})",vec![]).await?;
    ensure!(
        geometry.json() == &json!(true),
        "hardware grant controls overflow"
    );
    h.screenshot("hardware-grant-narrow").await?;
    h.driver.set_window_rect(0, 0, 1440, 1000).await?;
    h.driver
        .execute("window.__hardwareFetch.conflict=true", vec![])
        .await?;
    h.button("Save access").await?;
    h.text("Hardware changed. Refresh current access before saving.")
        .await?;
    ensure!(
        h.value("hardware-access").await? == "usbmuxd",
        "conflict lost grant draft"
    );
    h.button("Refresh current access").await?;
    h.text("Latest access loaded. Your draft is preserved; review and save.")
        .await?;
    ensure!(
        h.value("hardware-access").await? == "usbmuxd",
        "refresh lost the draft"
    );
    h.button("Save access").await?;
    h.text("USBMUXD_SOCKET_ADDRESS").await?;
    let recording = h
        .driver
        .execute(
            "return window.__hardwareFetch.status.desired.recording",
            vec![],
        )
        .await?;
    ensure!(
        recording.json() == &json!(true),
        "saving the draft overwrote concurrent recording change"
    );
    h.click(By::Id("hardware-recording")).await?;
    h.element(By::Css("#hardware-recording:not(:disabled)"))
        .await?;
    h.click(By::Id("hardware-recording")).await?;
    h.element(By::Css("#hardware-recording:not(:disabled)"))
        .await?;
    h.click(By::Css("button[aria-label='Refresh hardware activity']"))
        .await?;
    h.text("Port 62078").await?;
    h.text("usbmuxd · Connect").await?;
    h.screenshot("hardware-vm").await?;
    let state = h
        .driver
        .execute("return window.__hardwareFetch.status", vec![])
        .await?;
    ensure!(
        state.json()["desired"]["grants"][0]["access"] == "usbmuxd"
            && state.json()["desired"]["recording"] == true,
        "grant or recording not saved"
    );

    h.navigate("Hardware").await?;
    h.button("Bluetooth").await?;
    h.text("No observed devices.").await?;
    let started=h.driver.execute("return window.__hardwareFetch.requests.some(r=>r.path==='/v1/hardware/discovery'&&r.method==='POST')",vec![]).await?;
    ensure!(
        started.json() == &json!(false),
        "visiting inventory started discovery"
    );
    h.button("Discover devices").await?;
    h.text("Temporary device identity").await?;
    h.fill(
        "hardware-alias-00000000-0000-4000-8000-000000000002",
        "lab-sensor",
    )
    .await?;
    h.button("Enroll device").await?;
    h.text("lab-sensor").await?;
    h.absent(By::Id(
        "hardware-alias-00000000-0000-4000-8000-000000000002",
    ))
    .await?;
    h.button("Stop discovery").await?;
    h.screenshot("hardware-bluetooth").await?;
    h.click(By::Css(".hardware-table a.button")).await?;
    h.select_value("hardware-vm", vm_id).await?;
    ensure!(
        h.value("hardware-access").await? == "observe",
        "Bluetooth default is broader than observation"
    );
    h.select_value("hardware-access", "device").await?;
    h.text("Pairing does not renew this grant.").await?;
    super::responsive_forms::check(h, "hardware-bluetooth-grant").await?;
    h.button("Save access").await?;
    h.text("DBUS_SYSTEM_BUS_ADDRESS").await?;
    let state = h
        .driver
        .execute("return window.__hardwareFetch.status", vec![])
        .await?;
    ensure!(
        state.json()["desired"]["grants"]
            .as_array()
            .context("grants")?
            .len()
            == 2,
        "new grant replaced existing access"
    );
    h.row_button("lab-sensor", "Revoke").await?;
    h.modal_button("Revoke access").await?;
    h.absent(By::XPath("//tr[.//*[normalize-space(.)='lab-sensor']]"))
        .await?;
    let state = h
        .driver
        .execute("return window.__hardwareFetch.status", vec![])
        .await?;
    ensure!(
        state.json()["desired"]["grants"]
            .as_array()
            .context("grants")?
            .len()
            == 1
            && state.json()["endpoints"]["bluetooth"] == 32002,
        "revoke changed other grants or released the stable endpoint"
    );
    super::hardware_raw::verify(h, &raw_vm).await?;
    Ok(())
}
