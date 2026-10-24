use firemage_runtime::Runtime;
use firemage_wire::{LibraryNames, ManifestDocument, ServiceMapDefinition};

/// Refuses a manifest before anything is written when any name it would create or rename
/// breaks the 0.23 alias rule, listing every one. Names `owner` already holds are kept.
/// `preflight` and `direct apply` share it.
pub async fn ensure_new_names(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    document.ensure_new_names(&library(runtime, owner).await?)
}

/// `owner`'s library keyed as the apply sections match it.
async fn library(runtime: &Runtime, owner: &str) -> anyhow::Result<LibraryNames> {
    firemage_wire::ensure_asset_id(owner)?;
    let db = &runtime.db;
    let mut service_maps = std::collections::BTreeMap::new();
    for row in firemage_queries::service_maps(db, owner).await? {
        let definition: ServiceMapDefinition = serde_json::from_str(&row.spec)?;
        let routes = definition.routes.into_iter().map(|route| route.name);
        service_maps.insert(row.alias, routes.collect());
    }
    Ok(LibraryNames {
        secrets: names(firemage_queries::secrets(db, owner).await?, |row| row.name),
        kernels: (runtime.kernels().await?.into_iter())
            .map(|kernel| (kernel.name, kernel.alias))
            .collect(),
        assets: names(firemage_queries::file_assets(db, owner).await?, |row| {
            row.alias
        }),
        networks: names(firemage_queries::networks(db, owner).await?, |row| row.name),
        upstream_proxies: names(
            firemage_queries::upstream_proxies(db, Some(owner)).await?,
            |row| row.alias,
        ),
        egress: names(
            firemage_queries::egress_policies(db, Some(owner)).await?,
            |row| row.alias,
        ),
        credential_providers: names(
            firemage_queries::credential_providers(db, owner).await?,
            |row| row.name,
        ),
        mounts: names(firemage_queries::mounts_owned(db, owner).await?, |row| {
            row.name
        }),
        service_maps,
        vms: names(firemage_queries::vms(db, Some(owner)).await?, |row| {
            row.name
        }),
    })
}

fn names<T>(rows: Vec<T>, name: impl Fn(T) -> String) -> std::collections::BTreeSet<String> {
    rows.into_iter().map(name).collect()
}
