use firemage_cli_support::backend::Backend;
use firemage_wire::{LibraryNames, ManifestDocument};

/// Remote `manifest apply` uploads before the server's preflight, so new names that break
/// the alias rule are refused first. Anything the caller can see counts as held.
pub(crate) async fn ensure_new_names(
    backend: &Backend,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    if document
        .new_legacy_names(&LibraryNames::default())
        .is_empty()
    {
        return Ok(());
    }
    let mut library = LibraryNames {
        secrets: names(backend.secrets().await?, |row| row.name),
        kernels: (backend.kernels().await?.into_iter())
            .map(|kernel| (kernel.name, kernel.alias))
            .collect(),
        assets: names(backend.file_assets().await?, |row| row.alias),
        networks: names(backend.networks().await?, |row| row.spec.name),
        upstream_proxies: names(backend.catalog_proxies().await?, |row| row.input.alias),
        egress: names(backend.catalog_policies().await?, |row| row.input.alias),
        credential_providers: names(backend.catalog_credential_providers().await?, |row| {
            row.input.name
        }),
        mounts: names(backend.catalog_mounts().await?, |row| row.definition.name),
        vms: names(backend.vms().await?, |row| row.spec.name),
        ..LibraryNames::default()
    };
    // An administrator may see another owner's map under the same alias; keep both routes.
    for map in backend.service_maps().await? {
        let routes = map.definition.routes.into_iter().map(|route| route.name);
        let held = library.service_maps.entry(map.definition.alias);
        held.or_default().extend(routes);
    }
    document.ensure_new_names(&library)
}

fn names<T>(rows: Vec<T>, name: impl Fn(T) -> String) -> std::collections::BTreeSet<String> {
    rows.into_iter().map(name).collect()
}
