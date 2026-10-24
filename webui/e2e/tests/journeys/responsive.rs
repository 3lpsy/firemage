use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::{Value, json};
use thirtyfour::prelude::*;

const PAGES: &[(&str, &str)] = &[
    ("vms", "Virtual machines"),
    ("snapshots", "Snapshots"),
    ("kernels", "Kernels"),
    ("assets", "Assets"),
    ("credentials", "Credentials"),
    ("mounts", "Mounts"),
    ("services", "Services"),
    ("networks", "Networks"),
    ("egress", "Egress"),
    ("hardware", "Hardware"),
    ("host", "Host"),
    ("users", "Users"),
    ("tokens", "API tokens"),
    ("activity", "Activity"),
    ("config", "Configuration"),
];
const VM_TABS: &[(&str, &str, &str)] = &[
    ("overview", "Overview", "Resources"),
    ("overview/isolation", "Overview", "Isolation"),
    ("overview/configuration", "Overview", "Configuration"),
    ("serial", "Serial", ""),
    ("storage/attachments", "Storage", "Attachments"),
    ("storage/mounts", "Storage", "Mounts"),
    ("storage/volumes", "Storage", "Volumes"),
    ("storage/root-disk", "Storage", "Root Disk"),
    ("environment", "Environment", ""),
    ("credentials", "Credentials", ""),
    ("egress/policy", "Egress", "Policy"),
    ("egress/proxy", "Egress", "Proxy"),
    ("egress/socks", "Egress", "SOCKS5"),
    ("egress/rules", "Egress", "Rules"),
    ("egress/tunnels", "Egress", "Tunnels"),
    ("network", "Network", "Flows"),
    ("network/proxy", "Network", "Proxy"),
    ("network/tunnels", "Network", "Tunnels"),
    ("network/dns", "Network", "DNS"),
    ("network/service", "Network", "Service"),
    ("services", "Services", ""),
    ("hardware", "Hardware", ""),
    ("files", "Files", ""),
    ("boot/userdata", "Boot", "Userdata"),
    ("boot/configuration", "Boot", "Resolved configuration"),
    ("boot/seed-disk", "Boot", "Seed Disk"),
    ("boot/files", "Boot", "Boot files"),
    ("boot/memory-management", "Boot", "Memory Management"),
    ("snapshots", "Snapshots", ""),
    ("advanced/metadata", "Advanced", "Metadata"),
    ("advanced/firecracker-logs", "Advanced", "Firecracker Logs"),
    ("advanced/firecracker-api", "Advanced", "Firecracker API"),
];

pub async fn responsive(h: &Harness) -> Result<()> {
    h.phone_viewport(320, 640).await?;
    h.assert_reflow("login").await?;
    h.login("admin").await?;
    h.click(By::Id("navigation-button")).await?;
    h.element(By::Id("navigation-menu")).await?;
    h.driver
        .action_chain()
        .send_keys(Key::Escape)
        .perform()
        .await?;
    h.wait_js("document.activeElement.id", "navigation-button")
        .await?;
    h.navigate("Networks").await?;
    h.button("+ Create network").await?;
    h.fill("network-name", "phone-draft").await?;
    h.driver.execute("const input=document.getElementById('network-name');input.focus();input.setSelectionRange(0,5);window.__responsiveDraft={input,hash:location.hash,history:history.length}", vec![]).await?;
    h.phone_viewport(844, 390).await?;
    ensure!(
        h.value("network-name").await? == "phone-draft",
        "rotation lost dialog draft"
    );
    h.phone_viewport(390, 500).await?;
    h.assert_reflow("network-dialog-keyboard").await?;
    for scale in [1.5, 1.0] {
        thirtyfour::extensions::cdp::ChromeDevTools::new(h.driver.handle.clone())
            .execute_cdp_with_params(
                "Emulation.setPageScaleFactor",
                json!({"pageScaleFactor":scale}),
            )
            .await?;
        let retained = h.driver.execute("const before=window.__responsiveDraft, input=document.getElementById('network-name');return input===before.input && document.activeElement===input && input.selectionStart===0 && input.selectionEnd===5 && input.value==='phone-draft' && location.hash===before.hash && history.length===before.history", vec![]).await?.convert::<bool>()?;
        ensure!(
            retained,
            "viewport or page zoom lost draft, focus, selection or history"
        );
    }
    h.click(By::Css("button[aria-label='Close dialog']"))
        .await?;
    h.phone_viewport(320, 640).await?;
    for &(route, title) in PAGES {
        h.driver.goto(format!("{}#{route}", h.url)).await?;
        h.wait_js(
            "document.querySelector('.breadcrumb strong')?.textContent",
            title,
        )
        .await?;
        route_viewports(h, route).await?;
    }
    for (tab, label) in [
        ("keys", "Keys & certificates"),
        ("providers", "Credential providers"),
        ("secrets", "Secrets"),
        ("trust", "Server trust"),
        ("activity", "Activity"),
    ] {
        let route = format!("credentials/{tab}");
        h.driver.goto(format!("{}#{route}", h.url)).await?;
        h.wait_js(&format!("String(document.querySelector('.credentials-page .tabs > .active')?.textContent.trim().startsWith('{label}'))"), "true").await?;
        settled(h, &route).await?;
        route_viewports(h, &route).await?;
    }
    let network: Value = h.client.post(format!("{}/v1/networks", h.url)).bearer_auth(&h.token)
        .json(&json!({"name":"responsive-isolated","subnet":"192.0.2.0/24","gateway":"192.0.2.1","policy":{"mode":"isolated"}}))
        .send().await?.error_for_status()?.json().await?;
    let network_id = network["id"].as_str().context("responsive network id")?;
    let vm: Value = h.client.post(format!("{}/v1/vms", h.url)).bearer_auth(&h.token)
        .json(&json!({"name":"phone-worker","kind":"persistent","kernel":{"kind":"kernel","name":"vmlinux"},
            "rootfs":{"kind":"local","path":h.asset("rootfs.ext4")},"guest_agent":true,
            "web_terminal":{"command":["/bin/sh","-i"]},
            "environment":{"REGION":"west-with-a-long-value-for-small-screens"},
            "userdata":"#!/bin/sh\nprintf 'ready\\n'",
            "metadata":{"role":"responsive-review"},
            "network":{"network":network_id,"address":"192.0.2.2","mac":"02:00:00:00:00:02"},
            "volumes":[{"name":"cache","size_mib":64,"guest_path":"/var/lib/application-cache"}] }))
        .send().await?.error_for_status()?.json().await?;
    let id = vm["id"].as_str().context("VM id")?;
    for &(tab, group, sub) in VM_TABS {
        let route = format!("vms/{id}/{tab}");
        h.driver.goto(format!("{}#{route}", h.url)).await?;
        h.wait_js(
            "document.querySelector('.vm-full-page > .tabs > .active')?.textContent.trim()",
            group,
        )
        .await?;
        if !sub.is_empty() {
            h.wait_js("document.querySelector('.vm-full-page > .sub-tab-bar > .tabs > .active')?.textContent.trim()", sub).await?;
        }
        settled(h, &route).await?;
        route_viewports(h, &route).await?;
    }
    super::responsive_vm::populated(h, id).await?;
    h.driver.goto(format!("{}#vms", h.url)).await?;
    h.element(By::Css("main h1")).await?;
    for (width, height) in [
        (320, 640),
        (360, 780),
        (390, 844),
        (430, 932),
        (844, 390),
        (932, 430),
        (390, 500),
        (768, 1000),
        (1440, 1000),
    ] {
        h.phone_viewport(width, height).await?;
        h.assert_reflow(&format!("catalog-{width}x{height}"))
            .await?;
        h.screenshot(&format!("phone-catalog-{width}x{height}"))
            .await?;
    }
    super::responsive_terminal::terminal(h, id).await?;
    Ok(())
}

async fn settled(h: &Harness, route: &str) -> Result<()> {
    h.wait_js("String(!Array.from(document.querySelectorAll('main [role=status], main p')).some(el=>/^Loading\\b/.test(el.textContent.trim())))", "true").await?;
    let alerts = h.driver.execute("return Array.from(document.querySelectorAll('main [role=alert]')).map(el=>el.textContent.trim())", vec![]).await?.convert::<Vec<String>>()?;
    ensure!(
        alerts
            .iter()
            .all(|message| route.ends_with("/overview/configuration")
                && message.starts_with("local disk paths cannot be exported or imported")),
        "unexpected error at {route}: {alerts:?}"
    );
    if !alerts.is_empty() {
        println!("Responsive expected fixture error at {route}: {alerts:?}");
    }
    Ok(())
}

async fn route_viewports(h: &Harness, route: &str) -> Result<()> {
    for (width, height) in [
        (320, 640),
        (390, 844),
        (768, 1000),
        (1440, 1000),
        (844, 390),
        (390, 500),
    ] {
        h.phone_viewport(width, height).await?;
        h.assert_reflow(&format!("{route}-{width}x{height}"))
            .await?;
        if width == 320 || width == 1440 {
            h.screenshot(&format!("route-{}-{width}", route.replace('/', "-")))
                .await?;
            let previous_scroll = h.driver.execute(r#"
                const tabs=document.querySelector('.vm-full-page > .sub-tab-bar') || document.querySelector('.vm-full-page > .tabs');
                if(!tabs)return null;
                const position=[scrollX,scrollY];tabs.scrollIntoView({block:'start'});return position;
            "#,vec![]).await?.convert::<Option<Vec<f64>>>()?;
            if let Some(position) = previous_scroll {
                h.screenshot(&format!("route-{}-{width}-body", route.replace('/', "-")))
                    .await?;
                h.driver
                    .execute(
                        "scrollTo(arguments[0],arguments[1])",
                        vec![json!(position[0]), json!(position[1])],
                    )
                    .await?;
            }
        }
    }
    Ok(())
}
