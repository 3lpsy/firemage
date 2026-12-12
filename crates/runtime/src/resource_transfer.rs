use crate::Runtime;
use firemage_wire::{ConfigReference, VmSpec};

impl Runtime {
    pub(crate) async fn export_resource_connections(
        &self,
        owner: &str,
        spec: &mut VmSpec,
    ) -> anyhow::Result<()> {
        let proxies = firemage_queries::upstream_proxies(&self.db, Some(owner)).await?;
        spec.map_resource_proxies(|id| {
            proxies
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.alias.clone())
                .ok_or_else(|| {
                    firemage_errors::invalid!(
                        "resource upstream proxy is not in this owner's library"
                    )
                })
        })
    }

    pub(crate) async fn import_resource_connections(
        &self,
        owner: &str,
        spec: &mut VmSpec,
    ) -> anyhow::Result<Vec<ConfigReference>> {
        let proxies = firemage_queries::upstream_proxies(&self.db, Some(owner)).await?;
        let mut references = Vec::new();
        spec.map_resource_proxies(|alias| {
            let row = proxies
                .iter()
                .find(|row| row.alias == alias)
                .ok_or_else(|| {
                    firemage_errors::invalid!(
                        "resource upstream proxy alias is not in this owner's library"
                    )
                })?;
            references.push(ConfigReference {
                kind: "Resource upstream proxy".into(),
                alias: row.alias.clone(),
            });
            Ok(row.id.clone())
        })?;
        Ok(references)
    }
}
