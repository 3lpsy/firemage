use anyhow::Result;
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn controls(h: &Harness, id: &str) -> Result<()> {
    h.driver.execute(r#"
const id = arguments[0], original = window.fetch;
window.__liveUpdatesOriginal = original;
window.__liveUpdateState = 'running';
window.fetch = async function(input, init) {
    const path = new URL(typeof input === 'string' ? input : input.url, location.origin).pathname;
    const response = await original.call(window, input, init);
    if ((init?.method || input.method || 'GET') !== 'GET' || !response.ok) return response;
    if (path !== `/v1/vms/${id}` && path !== `/v1/vms/${id}/update-status`) return response;
    const value = await response.json();
    if (path.endsWith('/update-status')) {
        value.fields = ['mounts', 'services', 'monitoring', 'egress_policies', 'security.cpu_percent', 'web_terminal', 'web_terminal.command']
            .map(field => ({field, mode: window.__liveUpdateState === 'paused' && field === 'web_terminal' ? 'unavailable' : 'live', reason: null}));
    } else value.state = window.__liveUpdateState;
    return new Response(JSON.stringify(value), {status: 200, headers: {'content-type':'application/json'}});
};
"#, vec![json!(id)]).await?;
    h.driver.goto(format!("{}#vms/{id}/edit", h.url)).await?;
    h.element(By::Css("[data-update-field='mounts']")).await?;
    h.text("Applying mount changes pauses the workload").await?;
    for field in ["vm-cpus", "vm-memory"] {
        anyhow::ensure!(
            !h.driver.find(By::Id(field)).await?.is_enabled().await?,
            "running {field} was editable"
        );
    }
    anyhow::ensure!(
        h.element(By::Id("vm-name")).await?.is_enabled().await?,
        "live name was disabled"
    );
    h.click(By::Css(
        ".form-index button[aria-controls='vm-section-environment']",
    ))
    .await?;
    anyhow::ensure!(
        !h.driver
            .find(By::XPath(
                "//button[normalize-space(.)='Configure environment']"
            ))
            .await?
            .is_enabled()
            .await?,
        "live environment was editable"
    );
    h.click(By::Css(
        ".form-index button[aria-controls='vm-section-mounts']",
    ))
    .await?;
    let hint = h
        .element(By::XPath(
            "//p[@data-update-field='mounts' and contains(.,'Applies now')]",
        ))
        .await?;
    anyhow::ensure!(
        hint.text().await?.contains("Applies now"),
        "live mount hint missing"
    );
    anyhow::ensure!(
        h.element(By::XPath("//button[normalize-space(.)='+ Attach mount']"))
            .await?
            .is_enabled()
            .await?,
        "first live mount attachment was disabled"
    );
    h.screenshot("vm-live-update-controls").await?;
    h.button("Cancel").await?;
    h.driver
        .execute("window.__liveUpdateState = 'paused';", vec![])
        .await?;
    h.navigate("Virtual machines").await?;
    h.driver.goto(format!("{}#vms/{id}/edit", h.url)).await?;
    h.click(By::Css(
        ".form-index button[aria-controls='vm-section-terminal']",
    ))
    .await?;
    h.element(By::XPath(
        "//p[@data-update-field='web_terminal.command' and contains(.,'Applies now')]",
    ))
    .await?;
    anyhow::ensure!(
        !h.driver
            .find(By::Id("vm-web-terminal"))
            .await?
            .is_enabled()
            .await?,
        "paused shell toggle was enabled"
    );
    anyhow::ensure!(
        h.element(By::Id("vm-shell-command"))
            .await?
            .is_enabled()
            .await?,
        "paused future-shell command was disabled"
    );
    h.button("Cancel").await?;
    h.driver.execute("window.fetch = window.__liveUpdatesOriginal; delete window.__liveUpdatesOriginal; delete window.__liveUpdateState;", vec![]).await?;
    Ok(())
}
