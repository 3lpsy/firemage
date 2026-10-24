use anyhow::{Context, Result};
use firemage_webui_e2e::Harness;
use serde_json::Value;
use thirtyfour::prelude::*;

pub async fn create(h: &Harness) -> Result<String> {
    h.navigate("Credentials").await?;
    h.tab("Secrets").await?;
    for (name, value) in [
        ("mount-access", "fixture-access-private"),
        ("mount-secret", "fixture-secret-private"),
    ] {
        h.button("Create secret").await?;
        h.fill("secret-name", name).await?;
        h.fill("secret-value", value).await?;
        h.modal_button("Save secret").await?;
        h.absent(By::Css("[role='dialog']")).await?;
    }
    h.tab("Credential providers").await?;
    h.button("Create credential provider").await?;
    h.fill("provider-name", "object-credentials").await?;
    h.select_value("provider-access", "mount-access").await?;
    h.select_value("provider-secret", "mount-secret").await?;
    h.modal_button("Save provider").await?;
    h.absent(By::Css("[role='dialog']")).await?;
    h.text("object-credentials").await?;
    let rows = h.api("/v1/credential-providers").await?;
    let row = rows
        .as_array()
        .context("provider list")?
        .first()
        .context("provider")?;
    let id = row["id"].as_str().context("provider ID")?.to_owned();
    anyhow::ensure!(
        !rows.to_string().contains("-private"),
        "provider response leaked credentials"
    );
    super::secrets_tabs::secrets_tabs(h, &id).await?;
    h.click(By::LinkText("object-credentials")).await?;
    edit_with_delayed_choices(h).await?;
    let mut concurrent = row.clone();
    concurrent["name"] = "object-credentials-newer".into();
    h.client
        .put(format!("{}/v1/credential-providers/{id}", h.url))
        .bearer_auth(&h.token)
        .json(&update_body(&concurrent))
        .send()
        .await?
        .error_for_status()?;
    h.fill("provider-name", "stale-provider-name").await?;
    h.modal_button("Save provider").await?;
    h.text("catalog revision changed").await?;
    anyhow::ensure!(
        h.api(&format!("/v1/credential-providers/{id}")).await?["name"]
            == "object-credentials-newer",
        "stale provider form overwrote newer version"
    );
    h.modal_button("Cancel").await?;
    h.button("Create credential provider").await?;
    h.fill("provider-name", "unauthorized-metadata").await?;
    h.select_value("provider-source", "metadata").await?;
    h.fill("provider-profile", "ungranted-profile").await?;
    h.modal_button("Save provider").await?;
    h.text("metadata profile is not authorized").await?;
    h.modal_button("Cancel").await?;
    h.screenshot("credential-providers").await?;
    Ok(id)
}

// Keep real references selected as delayed metadata arrives and the choice page changes.
async fn edit_with_delayed_choices(h: &Harness) -> Result<()> {
    h.driver.execute(r#"
        const original=window.fetch.bind(window), size=localStorage.getItem('firemage.table-page-size');
        localStorage.setItem('firemage.table-page-size','10');
        let release;
        const ready=new Promise(resolve=>release=resolve);
        window.__providerChoices={release,restore(){window.fetch=original;
            if(size===null)localStorage.removeItem('firemage.table-page-size');
            else localStorage.setItem('firemage.table-page-size',size);}};
        window.fetch=async(input,init={})=>{
            const response=await original(input,init);
            const path=new URL(typeof input==='string'?input:input.url,location.origin).pathname;
            if(path!=='/v1/secrets'||(init.method||input.method||'GET')!=='GET')return response;
            const rows=await response.json();
            await ready;
            const extra=Array.from({length:30},(_,index)=>({...rows[0],name:`picker-choice-${String(index+1).padStart(3,'0')}`}));
            return new Response(JSON.stringify([...extra,...rows]),{status:200,headers:{'Content-Type':'application/json'}});
        };
    "#, vec![]).await?;
    h.button("Edit provider").await?;
    h.wait_js(
        "String(document.getElementById('provider-access')?.disabled)",
        "true",
    )
    .await?;
    selected_provider_secrets(h).await?;
    h.driver
        .execute("window.__providerChoices.release()", vec![])
        .await?;
    h.wait_js(
        "String(document.getElementById('provider-access')?.disabled)",
        "false",
    )
    .await?;
    selected_provider_secrets(h).await?;
    for page in [2, 4] {
        h.click(By::XPath(format!(
            "//*[@id='provider-access']/following-sibling::nav//button[@aria-label='Page {page}']"
        )))
        .await?;
        h.wait_js("document.getElementById('provider-access').parentElement.querySelector('[aria-current=page]')?.textContent", &page.to_string()).await?;
        selected_provider_secrets(h).await?;
    }
    h.fill("provider-access-search", "picker-choice-009")
        .await?;
    h.wait_js("document.getElementById('provider-access').parentElement.querySelector('.table-page-range')?.textContent", "1 to 1 of 1").await?;
    selected_provider_secrets(h).await?;
    h.fill("provider-access-search", "").await?;
    h.driver
        .execute("window.__providerChoices.restore()", vec![])
        .await?;
    Ok(())
}

async fn selected_provider_secrets(h: &Harness) -> Result<()> {
    h.wait_js(
        "document.getElementById('provider-access')?.value",
        "mount-access",
    )
    .await?;
    h.wait_js(
        "document.getElementById('provider-secret')?.value",
        "mount-secret",
    )
    .await
}

fn update_body(row: &Value) -> Value {
    serde_json::json!({"revision":row["revision"], "name":row["name"], "source":row["source"]})
}

pub async fn object_mount(h: &Harness, provider: &str) -> Result<String> {
    h.navigate("Mounts").await?;
    h.button("Create mount").await?;
    h.fill("mount-name", "object-files").await?;
    h.select_value("mount-source", "garage").await?;
    h.fill("mount-endpoint-url", "http://127.0.0.1:9").await?;
    h.fill("mount-region", "garage").await?;
    h.fill("mount-bucket", "browser-fixture").await?;
    h.fill("mount-prefix", "mounts/files").await?;
    h.select_value("mount-provider", provider).await?;
    h.button("Create mount").await?;
    h.absent(By::Css(".mount-editor")).await?;
    h.text("object-files").await?;
    let rows = h.api("/v1/mounts").await?;
    let row = rows
        .as_array()
        .context("mount list")?
        .iter()
        .find(|r| r["name"] == "object-files")
        .context("object mount")?;
    anyhow::ensure!(
        row["source"]["credential_provider"] == provider
            && row["source"]["upstream_proxy"].is_null(),
        "object mount lost provider or default proxy choice"
    );
    let id = row["id"].as_str().context("mount ID")?.to_owned();
    super::mounts::expand(h, "object-files").await?;
    h.button("Edit").await?;
    h.element(By::Css(format!(
        "#mount-provider option[value='{provider}']"
    )))
    .await?;
    anyhow::ensure!(
        h.value("mount-provider").await? == provider,
        "object mount editor lost provider selection"
    );
    h.button("Cancel").await?;
    delete_provider(h).await?;
    h.text("catalog resource is in use").await?;
    anyhow::ensure!(
        h.api("/v1/credential-providers")
            .await?
            .as_array()
            .context("providers")?
            .len()
            == 1,
        "referenced provider was deleted"
    );
    Ok(id)
}

pub async fn remove(h: &Harness) -> Result<()> {
    delete_provider(h).await?;
    h.text("No credential providers").await?;
    Ok(())
}

// Deletion lives in the provider's drawer on the Credential providers tab.
async fn delete_provider(h: &Harness) -> Result<()> {
    h.navigate("Credentials").await?;
    h.tab("Secrets").await?;
    h.tab("Credential providers").await?;
    h.click(By::LinkText("object-credentials-newer")).await?;
    h.button("Delete provider").await?;
    h.modal_button("Delete provider").await
}
