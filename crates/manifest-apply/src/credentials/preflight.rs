use super::catalog::{ensure_existing_trust, key_ids, proxy_ids, trust_input};
use firemage_runtime::Runtime;
use firemage_wire::*;

pub async fn preflight_credentials(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    key_ids(runtime, owner, document).await?;
    let mut proxies = proxy_ids(runtime, owner).await?;
    for proxy in &document.upstream_proxies {
        proxies
            .entry(proxy.alias.clone())
            .or_insert_with(|| "00000000-0000-4000-8000-000000000001".into());
    }
    let existing = runtime.server_trusts(owner).await?;
    for reference in &document.server_trust {
        let input = trust_input(reference, &proxies)?;
        if let Some(row) = existing.iter().find(|row| row.alias == input.alias) {
            ensure_existing_trust(reference, &input, row)?;
        }
    }
    Ok(())
}
