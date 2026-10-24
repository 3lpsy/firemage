use anyhow::{Result, ensure};
use firemage_webui_e2e::Harness;
use serde_json::json;
use thirtyfour::prelude::*;

pub async fn remote_asset_replacement_recovery(h: &Harness) -> Result<()> {
    h.login("admin").await?;
    h.driver
        .execute(
            include_str!("remote_assets_fixture.js"),
            vec![json!({"id":"unused","spec":{}})],
        )
        .await?;
    h.driver
        .execute(
            r#"
            const original = window.fetch, state = window.__remoteAssets;
            state.replacements = [];
            window.fetch = async (input, init = {}) => {
                const url = new URL(typeof input === 'string' ? input : input.url, location.href);
                if (url.pathname === `/v1/assets/${state.assets[0].id}/import`
                    && (init.method || input.method) === 'PUT') {
                    const body = JSON.parse(init.body ?? await input.clone().text());
                    state.replacements.push(body);
                    return new Promise(resolve => {
                        state.finishReplacement = status => {
                            delete state.finishReplacement;
                            if (status === 200) state.assets[0].filename = body.filename;
                            resolve(new Response(JSON.stringify(status === 200 ? state.assets[0]
                                : {error: 'Replacement download failed'}), {
                                status, headers: {'Content-Type': 'application/json'},
                            }));
                        };
                    });
                }
                return original(input, init);
            };
            "#,
            vec![],
        )
        .await?;
    h.navigate("Assets").await?;
    h.row_button("remote-config", "Replace from URL").await?;
    h.fill("asset-replace-url", "https://example.com/replacement.toml")
        .await?;
    h.click(By::Id("asset-auth-basic")).await?;
    h.select_value("asset-auth-username", "repo-user").await?;
    h.select_value("asset-auth-password", "repo-token").await?;
    h.modal_button("Replace from URL").await?;
    h.wait_js("typeof window.__remoteAssets.finishReplacement", "function")
        .await?;
    ensure!(
        !h.visible_element(By::Id("asset-replace-url"))
            .await?
            .is_enabled()
            .await?
    );
    h.click(By::Css("[role='dialog'] button[aria-label='Close dialog']"))
        .await?;
    assert_replacement_open(h).await?;
    h.visible_element(By::Css("[role='dialog']"))
        .await?
        .send_keys(Key::Escape)
        .await?;
    assert_replacement_open(h).await?;
    h.driver
        .execute(
            "document.querySelector('.modal-backdrop').dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true}))",
            vec![],
        )
        .await?;
    assert_replacement_open(h).await?;
    h.wait_js("String(window.__remoteAssets.replacements.length)", "1")
        .await?;

    h.driver
        .execute("window.__remoteAssets.finishReplacement(400)", vec![])
        .await?;
    h.text("Replacement download failed").await?;
    ensure!(h.value("asset-replace-url").await? == "https://example.com/replacement.toml");
    ensure!(h.value("asset-auth-password").await? == "repo-token");
    h.fill("asset-replace-filename", "replaced.toml").await?;
    h.modal_button("Replace from URL").await?;
    h.wait_js("String(window.__remoteAssets.replacements.length)", "2")
        .await?;
    let requests = h
        .driver
        .execute("return window.__remoteAssets.replacements", vec![])
        .await?;
    ensure!(requests.json()[1]["auth"]["basic"]["password_secret"] == "repo-token");
    h.driver
        .execute("window.__remoteAssets.finishReplacement(200)", vec![])
        .await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.text("replaced.toml").await?;
    Ok(())
}

async fn assert_replacement_open(h: &Harness) -> Result<()> {
    let open = h.driver.execute_async(
        "const done = arguments[arguments.length - 1]; requestAnimationFrame(() => requestAnimationFrame(() => done(!!document.querySelector('[role=dialog][aria-label=\"Replace asset from URL\"]'))));",
        vec![],
    ).await?;
    ensure!(
        open.json() == &json!(true),
        "pending replacement dialog was dismissed"
    );
    Ok(())
}
