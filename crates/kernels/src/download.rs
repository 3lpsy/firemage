use crate::Catalog;
use firemage_outbound::{ClientPolicy, PublicResolver};
use firemage_wire::KernelImport;

/// Direct download that may reach public destinations only.
pub async fn fetch(
    catalog: &Catalog,
    input: &KernelImport,
) -> anyhow::Result<tempfile::NamedTempFile> {
    fetch_with_policy(
        catalog,
        input,
        &Default::default(),
        &PublicResolver::default(),
        &firemage_outbound::NoSecrets,
    )
    .await
}

/// `destinations` vets the URL and every redirect hop, as in `download_with_policy`.
pub async fn fetch_with_policy(
    catalog: &Catalog,
    input: &KernelImport,
    policy: &ClientPolicy,
    destinations: &PublicResolver,
    secrets: &dyn firemage_request_signing::SecretResolver,
) -> anyhow::Result<tempfile::NamedTempFile> {
    firemage_wire::ensure_kernel_name(&input.name)?;
    Ok(catalog
        .directory()
        .download_with_policy(
            &input.url,
            (!input.sha256.is_empty()).then_some(input.sha256.as_str()),
            policy,
            destinations,
            secrets,
        )
        .await?
        .file)
}

pub async fn fetch_routed(
    catalog: &Catalog,
    input: &KernelImport,
    client: &firemage_outbound::RoutedClient,
) -> anyhow::Result<tempfile::NamedTempFile> {
    input.validate()?;
    Ok(catalog
        .directory()
        .download_routed(
            &input.url,
            (!input.sha256.is_empty()).then_some(input.sha256.as_str()),
            client,
        )
        .await?
        .file)
}
