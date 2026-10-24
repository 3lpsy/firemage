use anyhow::{Context, Result};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::prelude::*;

pub async fn vm_tab_memory(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    let mut ids = Vec::new();
    for name in ["remember-first", "remember-second"] {
        let vm: Value = h
            .client
            .post(format!("{}/v1/vms", h.url))
            .bearer_auth(&h.token)
            .json(
                &json!({"name":name,"kind":"persistent","kernel":{"kind":"kernel","name":"vmlinux"},
                "rootfs":{"kind":"local","path":h.asset("rootfs.ext4")},
                "guest_agent":true,"web_terminal":{"command":["/bin/sh","-i"],
                    "sessions":{"codex":{"command":["/bin/sh","-i"]}}}}),
            )
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        ids.push(vm["id"].as_str().context("VM id")?.to_owned());
    }
    let id = &ids[0];
    h.driver
        .goto(format!("{}#vms/{id}/storage/mounts", h.url))
        .await?;
    active_subtab(h, "Mounts").await?;
    h.button("Overview").await?;
    h.button("Storage").await?;
    active_subtab(h, "Mounts").await?;
    h.wait_js("location.hash", &format!("#vms/{id}/storage/mounts"))
        .await?;
    h.button("Attachments").await?;
    h.driver.back().await?;
    active_subtab(h, "Mounts").await?;
    h.driver.refresh().await?;
    active_subtab(h, "Mounts").await?;
    h.button("Overview").await?;
    h.button("Storage").await?;
    active_subtab(h, "Mounts").await?;
    h.driver.goto(format!("{}#vms/{}", h.url, ids[1])).await?;
    h.button("Storage").await?;
    active_subtab(h, "Attachments").await?;
    h.driver
        .goto(format!("{}#vms/{id}/overview", h.url))
        .await?;
    h.button("Storage").await?;
    active_subtab(h, "Mounts").await?;

    h.driver
        .execute(include_str!("web_shell_fixture.js"), vec![json!(id)])
        .await?;
    h.driver.execute("window.__webShell.fail=false;window.__webShell.sessions=[{name:'codex',state:'running',attached:false,rows:24,cols:80,started:1,program:'/bin/sh'}];", vec![]).await?;
    h.navigate("Virtual machines").await?;
    h.driver
        .goto(format!("{}#vms/{id}/web-shell", h.url))
        .await?;
    shell_status(h, "Connected").await?;
    h.button("codex").await?;
    shell_status(h, "Attached").await?;
    h.button("Storage").await?;
    active_subtab(h, "Mounts").await?;
    h.driver.execute("window.__webShell.deferListing=true;window.__webShell.beforeRestore=window.__webShell.posts;", vec![]).await?;
    h.button("Web Shell").await?;
    h.wait_js("typeof window.__webShell.resolveListing", "function")
        .await?;
    h.wait_js(
        "String(window.__webShell.posts === window.__webShell.beforeRestore)",
        "true",
    )
    .await?;
    h.button("Ephemeral shell").await?;
    shell_status(h, "Connected").await?;
    h.driver.execute_async("const done=arguments[arguments.length-1];window.__webShell.resolveListing();requestAnimationFrame(()=>requestAnimationFrame(done));",vec![]).await?;
    ticket(h, "{}").await?;
    h.element(By::XPath("//*[@aria-label='Shell sessions']//button[@aria-selected='true' and normalize-space(.)='Ephemeral shell']")).await?;
    h.button("codex").await?;
    shell_status(h, "Attached").await?;
    h.button("Storage").await?;
    h.button("Web Shell").await?;
    shell_status(h, "Attached").await?;
    ticket(h, r#"{"session":"codex"}"#).await?;

    h.driver.goto(format!("{}#vms/{id}/shell", h.url)).await?;
    shell_status(h, "Connected").await?;
    ticket(h, "{}").await?;
    h.button("codex").await?;
    shell_status(h, "Attached").await?;
    h.click(By::Css(".shell-back")).await?;
    shell_status(h, "Attached").await?;
    ticket(h, r#"{"session":"codex"}"#).await?;

    h.button("Overview").await?;
    h.driver.execute("window.__webShell.sessions=[];window.__webShell.webTerminal={command:['/bin/sh','-i']};", vec![]).await?;
    h.navigate("Virtual machines").await?;
    h.driver
        .goto(format!("{}#vms/{id}/web-shell", h.url))
        .await?;
    shell_status(h, "Connected").await?;
    ticket(h, "{}").await?;
    h.absent(By::XPath(
        "//*[@aria-label='Shell sessions']//button[normalize-space(.)='codex']",
    ))
    .await?;
    h.screenshot("vm-tab-memory").await?;
    h.button("Overview").await?;
    h.driver.execute("window.fetch=window.__webShell.original;window.WebSocket=window.__webShell.OriginalSocket;window.Terminal=window.__webShell.OriginalTerminal;delete window.__webShell;",vec![]).await?;
    Ok(())
}

async fn active_subtab(h: &Harness, label: &str) -> Result<()> {
    h.element(By::XPath(format!("//*[@id='vm-detail']//*[contains(@class,'sub-tab-bar')]//button[contains(@class,'active') and normalize-space(.)='{label}']"))).await?;
    Ok(())
}

async fn shell_status(h: &Harness, label: &str) -> Result<()> {
    h.element(By::XPath(format!(
        "//span[contains(@class,'shell-status') and normalize-space(.)='{label}']"
    )))
    .await?;
    Ok(())
}

async fn ticket(h: &Harness, body: &str) -> Result<()> {
    h.wait_js("JSON.stringify(window.__webShell.bodies.at(-1))", body)
        .await?;
    Ok(())
}
