use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn verify(h: &Harness, vm: &Value) -> Result<()> {
    let vm_id = vm["id"].as_str().context("raw USB VM id")?;
    h.driver.execute("window.__hardwareFetch.observations.push({id:'00000000-0000-4000-8000-000000000004',revision:1,identity:{kind:'raw-usb',vendor:1027,product:24577,serial:'SERIAL-1',descriptor_sha256:'a'.repeat(64),observation:null},name:'USB serial adapter',lifetime:'durable'})", vec![]).await?;
    h.navigate("Hardware").await?;
    h.button("Raw USB").await?;
    h.text("Attaches a whole USB device to one VM.").await?;
    h.text("USB serial adapter").await?;
    h.absent(By::XPath("//tr[.//*[normalize-space(.)='dev-usb']]"))
        .await?;
    h.fill(
        "hardware-alias-00000000-0000-4000-8000-000000000004",
        "serial-adapter",
    )
    .await?;
    h.button("Enroll device").await?;
    h.text("serial-adapter").await?;
    h.click(By::XPath(
        "//tr[.//*[normalize-space(.)='serial-adapter']]//a[normalize-space(.)='Grant access']",
    ))
    .await?;
    h.select_value("hardware-vm", vm_id).await?;
    h.text("Gives this VM exclusive access to the whole USB device.")
        .await?;
    h.text("Applies on next start.").await?;
    ensure!(
        h.value("hardware-access").await? == "raw-usb",
        "wrong USB method"
    );
    h.button("Save access").await?;
    h.text("Raw USB works without a VM network.").await?;
    h.absent(By::Css(".hardware-settings")).await?;
    let status = h
        .driver
        .execute("return window.__hardwareFetch.raw", vec![])
        .await?;
    ensure!(
        status.json()["desired"]["grants"]
            .as_array()
            .context("raw grants")?
            .len()
            == 1
            && status.json()["endpoints"] == json!({"usbmuxd":null,"bluetooth":null}),
        "raw grant reserved a network endpoint"
    );
    h.row_button("serial-adapter", "Revoke").await?;
    h.text("Safely unmount guest storage first.").await?;
    h.modal_button("Revoke access").await?;
    h.text("No hardware access granted.").await?;

    // A running guest without VHCI cannot take host ownership; a compatible guest can attach live.
    h.driver
        .execute("window.__hardwareFetch.rawVm.state='running'", vec![])
        .await?;
    open_grant(h, vm_id).await?;
    h.element(By::XPath(
        "//p[@data-update-field='raw-usb' and contains(.,'The current guest kernel has no VHCI controller.') and contains(.,'Select a compatible kernel; this requires a VM restart.')]",
    ))
    .await?;
    h.visible_element(By::Css(".hardware-editor button[type='submit']:disabled"))
        .await?;
    h.driver
        .execute(
            "window.__hardwareFetch.raw.raw_usb={method:'raw-usb',state:'present',reason:null}",
            vec![],
        )
        .await?;
    open_grant(h, vm_id).await?;
    h.text("Raw USB can be attached and removed without a VM restart.")
        .await?;
    h.button("Save access").await?;
    h.absent(By::Css(".hardware-settings")).await?;
    h.click(By::Id("hardware-recording")).await?;
    h.element(By::Css("#hardware-recording:not(:disabled)"))
        .await?;
    h.click(By::Css("button[aria-label='Refresh hardware activity']"))
        .await?;
    h.element(By::XPath(
        "//td[contains(.,'12 submitted · 11 completed') and contains(.,'Transfer errors: 1')]",
    ))
    .await?;
    h.text("Raw USB · Transfer").await?;
    h.screenshot("hardware-raw-usb").await?;
    h.row_button("serial-adapter", "Revoke").await?;
    h.modal_button("Revoke access").await?;
    Ok(())
}

async fn open_grant(h: &Harness, vm: &str) -> Result<()> {
    h.navigate("Hardware").await?;
    h.click(By::XPath(
        "//tr[.//*[normalize-space(.)='serial-adapter']]//a[normalize-space(.)='Grant access']",
    ))
    .await?;
    h.select_value("hardware-vm", vm).await?;
    h.text("Grant hardware access").await?;
    Ok(())
}
