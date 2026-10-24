use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn guest_agent_and_memory(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    h.navigate("Virtual machines").await?;
    h.button("+ Create VM").await?;
    h.fill("vm-name", "optional-agent").await?;
    h.select_kernel("vmlinux").await?;
    h.fill("vm-rootfs", "alpine:3.22").await?;
    h.radio("vm-kind", "Persistent").await?;

    section(h, "guest-agent").await?;
    agent_state(h, false, false).await?;
    section(h, "memory-management").await?;
    switch_state(h, "vm-memory-reclaim", false).await?;
    h.element(By::Id("vm-memory-reclaim"))
        .await?
        .click()
        .await?;
    agent_state(h, false, false).await?;

    section(h, "terminal").await?;
    h.element(By::Id("vm-web-terminal")).await?.click().await?;
    agent_state(h, true, true).await?;
    h.text("Required by: Terminal sessions.").await?;
    h.element(By::Id("vm-web-terminal")).await?.click().await?;
    agent_state(h, false, false).await?;

    h.element(By::Id("vm-guest-agent")).await?.click().await?;
    h.radio("asset-source", "Local Disk").await?;
    h.fill("vm-rootfs", &h.asset("rootfs.ext4")).await?;
    h.text("This disk must include the Firemage guest agent")
        .await?;
    h.text("Firemage cannot install or start it automatically.")
        .await?;
    h.screenshot("guest-agent-custom-disk-warning").await?;
    h.radio("asset-source", "OCI Image").await?;
    h.fill("vm-rootfs", "alpine:3.22").await?;

    h.element(By::Css("button[aria-label='Change runtime']"))
        .await?
        .click()
        .await?;
    h.radio("runtime-mode", "Bring your own socket").await?;
    agent_state(h, false, true).await?;
    h.radio("runtime-mode", "Managed by Firemage").await?;
    agent_state(h, false, false).await?;
    switch_state(h, "vm-memory-reclaim", false).await?;
    h.element(By::Id("vm-guest-agent")).await?.click().await?;
    h.element(By::Id("vm-memory-reclaim"))
        .await?
        .click()
        .await?;

    h.button("Full TOML").await?;
    let mut draft: toml::Value = toml::from_str(&h.value("vm-toml").await?)?;
    ensure!(draft["guest_agent"].as_bool() == Some(true));
    ensure!(draft["memory_management"]["reclaim"].as_bool() == Some(true));
    draft["memory_management"]["reclaim"] = toml::Value::Boolean(false);
    h.fill("vm-toml", &toml::to_string_pretty(&draft)?).await?;
    h.button("Guided setup").await?;
    section(h, "memory-management").await?;
    switch_state(h, "vm-memory-reclaim", false).await?;
    h.element(By::Id("vm-memory-reclaim"))
        .await?
        .click()
        .await?;
    section(h, "guest-agent").await?;
    agent_state(h, true, false).await?;
    h.button("Create VM").await?;
    h.absent(By::Css(".vm-editor-page")).await?;

    let rows = h.api("/v1/vms").await?;
    let vm = rows
        .as_array()
        .context("VM list")?
        .iter()
        .find(|vm| vm["spec"]["name"] == "optional-agent")
        .context("created VM")?;
    let id = vm["id"].as_str().context("VM id")?;
    ensure!(vm["spec"]["guest_agent"] == true);
    ensure!(vm["spec"]["memory_management"]["reclaim"] == true);
    ensure!(
        vm["state"] == "defined",
        "saving configuration started the VM"
    );

    h.button("Boot").await?;
    h.button("Memory Management").await?;
    h.text("Reclaim is configured.").await?;
    h.button("Configure memory").await?;
    switch_state(h, "vm-memory-reclaim", true).await?;
    super::responsive_forms::check(h, "vm-memory-management").await?;
    h.element(By::Id("vm-memory-reclaim"))
        .await?
        .click()
        .await?;
    h.modal_button("Save").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.screenshot("boot-memory-management-disabled").await?;
    let saved = h.api(&format!("/v1/vms/{id}")).await?;
    ensure!(saved["spec"]["memory_management"]["reclaim"] != true);
    ensure!(
        saved["spec"]["guest_agent"] == true,
        "memory edit changed agent policy"
    );

    h.driver.goto(format!("{}#vms/{id}/edit", h.url)).await?;
    h.element(By::Css(".vm-editor-page")).await?;
    section(h, "memory-management").await?;
    switch_state(h, "vm-memory-reclaim", false).await?;
    section(h, "guest-agent").await?;
    agent_state(h, true, false).await?;
    h.button("Full TOML").await?;
    let saved: toml::Value = toml::from_str(&h.value("vm-toml").await?)?;
    ensure!(saved["guest_agent"].as_bool() == Some(true));
    ensure!(
        saved
            .get("memory_management")
            .and_then(|v| v.get("reclaim"))
            .and_then(toml::Value::as_bool)
            != Some(true)
    );
    raw_usb_requirement(h, id).await?;
    Ok(())
}

async fn raw_usb_requirement(h: &Harness, id: &str) -> Result<()> {
    let mut hardware = h.api(&format!("/v1/vms/{id}/hardware")).await?;
    hardware["desired"]["grants"] = serde_json::json!([{
        "id":"11111111-1111-4111-8111-111111111111",
        "device":"22222222-2222-4222-8222-222222222222",
        "access":"raw-usb"
    }]);
    h.driver.execute(
        r#"const id=arguments[0], hardware=arguments[1], original=window.fetch.bind(window);
        const response=value=>new Response(JSON.stringify(value),{headers:{'Content-Type':'application/json'}});
        window.__restoreAgentHardware=()=>window.fetch=original;
        window.fetch=async(input,options)=>{
            const path=new URL(typeof input==='string'?input:input.url,location.origin).pathname;
            if(path===`/v1/vms/${id}/hardware`)return response(hardware);
            if(path===`/v1/vms/${id}`&&window.__legacyAgentGrant){
                const vm=await(await original(input,options)).json();vm.spec.guest_agent=false;return response(vm);
            }
            return original(input,options);
        };"#,
        vec![serde_json::json!(id), hardware],
    ).await?;
    h.driver
        .goto(format!("{}#vms/{id}/boot/configuration", h.url))
        .await?;
    h.element(By::Id("boot-guest-agent")).await?;
    h.text("Required by: Raw USB.").await?;
    h.driver.goto(format!("{}#vms/{id}/edit", h.url)).await?;
    section(h, "guest-agent").await?;
    agent_state(h, true, true).await?;
    h.text("Required by: Raw USB.").await?;
    h.screenshot("guest-agent-required-by-raw-usb").await?;
    h.driver
        .execute("window.__legacyAgentGrant=true", vec![])
        .await?;
    h.driver
        .goto(format!("{}#vms/{id}/boot/configuration", h.url))
        .await?;
    h.text("Required, but not configured").await?;
    h.text("Enable Guest agent in the VM configuration before starting this VM")
        .await?;
    h.driver
        .execute("window.__restoreAgentHardware()", vec![])
        .await?;
    Ok(())
}

async fn section(h: &Harness, name: &str) -> Result<()> {
    let section = h
        .element(By::Css(format!(
            "button[aria-controls='vm-section-{name}']"
        )))
        .await?;
    if section.attr("aria-expanded").await?.as_deref() != Some("true") {
        section.click().await?;
    }
    Ok(())
}

async fn agent_state(h: &Harness, checked: bool, disabled: bool) -> Result<()> {
    switch_state(h, "vm-guest-agent", checked).await?;
    h.wait_js(
        "String(document.getElementById('vm-guest-agent')?.disabled)",
        if disabled { "true" } else { "false" },
    )
    .await
}

async fn switch_state(h: &Harness, id: &str, checked: bool) -> Result<()> {
    h.wait_js(
        &format!("String(document.getElementById('{id}')?.checked)"),
        if checked { "true" } else { "false" },
    )
    .await
}
