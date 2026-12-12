use crate::support::{Harness, PASSWORD};
use anyhow::{Result, ensure};
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn credentials(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    h.driver
        .execute(include_str!("credentials_fixture.js"), vec![])
        .await?;
    h.navigate("Credentials").await?;
    expansion_stays_in_place(h).await?;
    h.button("Grant access").await?;
    h.select_value("grant-vm", "22222222-2222-4222-8222-222222222222")
        .await?;
    h.wait_js("String(window.__credentialFixture.pending.length)", "1")
        .await?;
    h.select_value("grant-vm", "33333333-3333-4333-8333-333333333333")
        .await?;
    h.wait_js("String(window.__credentialFixture.pending.length)", "2")
        .await?;
    h.driver
        .execute(
            "window.__credentialFixture.pending[0].release({revision:3,bindings:[]});",
            vec![],
        )
        .await?;
    h.driver.execute_async("const done=arguments[arguments.length-1];requestAnimationFrame(()=>requestAnimationFrame(done));",vec![]).await?;
    ensure!(
        h.driver
            .find_all(By::Css("[role=dialog] form"))
            .await?
            .is_empty(),
        "a stale VM response exposed a grant form for the new VM"
    );
    h.driver
        .execute(
            "window.__credentialFixture.pending[1].release({revision:9,bindings:[]});",
            vec![],
        )
        .await?;
    h.element(By::Css("[role=dialog] form")).await?;
    super::responsive_forms::check(h, "credential-grant").await?;
    h.modal_button("Grant access").await?;
    h.wait_js("String(window.__credentialFixture.writes.length)", "1")
        .await?;
    let writes = h
        .driver
        .execute("return window.__credentialFixture.writes", vec![])
        .await?;
    ensure!(
        writes.json()[0]["path"] == "/v1/vms/33333333-3333-4333-8333-333333333333/identities",
        "grant targeted stale VM"
    );
    ensure!(
        writes.json()[0]["body"]["revision"] == 9,
        "grant used stale revision"
    );
    h.screenshot("credentials-grant").await?;
    super::credential_editors::survives_refresh(h).await?;
    super::credential_editors::certificate_and_unlock(h).await?;
    trust_controls(h).await?;
    activity_fold(h).await?;

    h.client
        .post(format!("{}/v1/users", h.url))
        .bearer_auth(&h.token)
        .json(&json!({"username":"reader","password":PASSWORD,"admin":false}))
        .send()
        .await?
        .error_for_status()?;
    h.logout().await?;
    h.login("reader").await?;
    h.driver
        .execute(
            "window.__credentialFixture.requests=[];history.pushState(null,'','/secrets/providers');window.dispatchEvent(new PopStateEvent('popstate'));",
            vec![],
        )
        .await?;
    h.text("Administrator access is required for this tab.")
        .await?;
    h.wait_js("location.pathname", "/credentials/providers")
        .await?;
    h.driver.execute_async("const done=arguments[arguments.length-1];requestAnimationFrame(()=>requestAnimationFrame(done));",vec![]).await?;
    let calls=h.driver.execute("return window.__credentialFixture.requests.filter(r => r.path.startsWith('/v1/secrets') || r.path.startsWith('/v1/credential-providers'));",vec![]).await?;
    ensure!(
        calls.json().as_array().is_some_and(Vec::is_empty),
        "unauthorized legacy deep link fetched administrator catalogs"
    );
    h.absent(By::XPath(
        "//div[contains(@class,'tabs')]//button[normalize-space(.)='Secrets']",
    ))
    .await?;
    h.screenshot("credentials-reader").await?;
    h.driver
        .execute(
            "window.fetch=window.__credentialFixture.original;delete window.__credentialFixture;",
            vec![],
        )
        .await?;
    Ok(())
}

async fn expansion_stays_in_place(h: &Harness) -> Result<()> {
    h.driver.execute(r#"
        const state = window.__credentialFixture;
        state.usage = Array.from({length: 9}, (_, index) => ({
            vm_id: state.first, vm_name: `access-vm-${index + 1}`, same_key_opt_out: true,
            binding: {
                id: `binding-${index}`, vm_id: state.first, revision: 1, identity_id: state.key,
                alias: `ssh-${index}`, purpose: 'ssh_auth', enabled: true, configure_git: false,
                ssh: {remote_users: ['git'], trust_id: state.key, require_host_bound: index === 0},
                identity_alias: state.identity.alias, fingerprint: state.identity.active.fingerprint,
                status: 'ready', status_detail: null, agent_socket: null,
                public_configuration: null, next_retry_at: null
            }
        }));
        window.__credentialScroll = window.scrollY;
    "#, vec![]).await?;
    h.click(By::LinkText("managed-signing")).await?;
    h.text("access-vm-9").await?;
    h.driver.execute_async("const done=arguments[arguments.length-1];requestAnimationFrame(()=>requestAnimationFrame(done));",vec![]).await?;
    h.wait_js(
        "String(window.scrollY === window.__credentialScroll)",
        "true",
    )
    .await?;
    h.wait_js(
        "String(document.querySelectorAll('[aria-label=\"Credential details\"] table .notice').length)",
        "1",
    )
    .await?;
    for detail in h.driver.find_all(By::Css(".mount-detail-row")).await? {
        let before = detail.css_value("background-color").await?;
        h.driver
            .action_chain()
            .move_to_element_center(&detail)
            .perform()
            .await?;
        ensure!(
            detail.css_value("background-color").await? == before,
            "expanded credential details gained a hover background"
        );
    }
    super::responsive_vm::table_view(h, "credential-key-fold").await?;
    h.screenshot("credentials-expanded").await?;
    Ok(())
}

async fn trust_controls(h: &Harness) -> Result<()> {
    h.tab("Server trust").await?;
    h.click(By::LinkText("forge-trust")).await?;
    h.button("Edit / replace trust").await?;
    let confirmation = h
        .element(By::Css("[role=dialog] label.check input"))
        .await?;
    ensure!(
        !confirmation.is_selected().await?,
        "trust replacement was already confirmed"
    );
    confirmation.click().await?;
    ensure!(
        confirmation.is_selected().await?,
        "trust confirmation did not select"
    );
    confirmation.click().await?;
    ensure!(
        !confirmation.is_selected().await?,
        "trust confirmation could not be cleared"
    );
    super::responsive_forms::check(h, "server-trust-edit").await?;
    for (width, height) in [(1440, 1000), (390, 844)] {
        h.phone_viewport(width, height).await?;
        let aligned = h.driver.execute(r#"
            const input = document.querySelector('[role=dialog] label.check input');
            const label = input.parentElement, range = document.createRange();
            range.selectNode(label.lastChild);
            const icon = input.getBoundingClientRect(), text = range.getBoundingClientRect();
            const help = document.querySelector('[role=dialog] .info-button[title="Destination DNS"]');
            const helpRect = help.getBoundingClientRect(), dns = help.previousElementSibling.getBoundingClientRect();
            return Math.abs((icon.top + icon.bottom - text.top - text.bottom) / 2) < 2
                && Math.abs((helpRect.top + helpRect.bottom - dns.top - dns.bottom) / 2) < 2;
        "#, vec![]).await?;
        ensure!(
            aligned.json() == &json!(true),
            "trust confirmation or DNS help is misaligned at {width}px"
        );
        h.screenshot(&format!("trust-control-alignment-{width}"))
            .await?;
    }
    h.phone_viewport(1440, 1000).await?;
    h.modal_button("Cancel").await?;
    Ok(())
}

async fn activity_fold(h: &Harness) -> Result<()> {
    h.tab("Activity").await?;
    let toggle = h
        .element(By::Css("button[aria-controls='credential-event-event-1']"))
        .await?;
    let row = toggle.find(By::XPath("ancestor::tr")).await?;
    let height = row.rect().await?.height;
    ensure!(
        toggle
            .find(By::Css("svg path"))
            .await?
            .attr("d")
            .await?
            .as_deref()
            == Some("M9 6L15 12L9 18"),
        "collapsed activity chevron is not pointing right"
    );
    toggle.click().await?;
    h.element(By::Id("credential-event-event-1")).await?;
    ensure!(
        (row.rect().await?.height - height).abs() < 1.0,
        "activity details stretched the summary row"
    );
    ensure!(
        toggle
            .find(By::Css("svg path"))
            .await?
            .attr("d")
            .await?
            .as_deref()
            == Some("M6 9L12 15L18 9"),
        "expanded activity chevron is not pointing down"
    );
    super::responsive_vm::table_view(h, "credential-activity-fold").await?;
    h.screenshot("credential-activity-fold").await?;
    toggle.click().await?;
    h.absent(By::Id("credential-event-event-1")).await?;
    ensure!(
        toggle
            .find(By::Css("svg path"))
            .await?
            .attr("d")
            .await?
            .as_deref()
            == Some("M9 6L15 12L9 18"),
        "collapsed activity chevron did not return right"
    );
    Ok(())
}
