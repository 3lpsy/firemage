use crate::Runtime;
use firemage_orm::networks;
use firemage_wire::{Network, NetworkSpec, VmSpec};

fn view(row: networks::Model, usage: &super::usage::Usage) -> anyhow::Result<Network> {
    Ok(Network {
        vm_count: Some(usage.count(&row.id)),
        id: row.id,
        spec: serde_json::from_str(&row.spec)?,
    })
}

/// Network CRUD. List and get take `Option<&str>`: `None` is the administrator view over
/// every owner, `Some(owner)` only that owner's rows. Mutations always name the owner.
impl Runtime {
    pub async fn networks(&self, owner: Option<&str>) -> anyhow::Result<Vec<Network>> {
        let rows = match owner {
            Some(owner) => firemage_queries::networks(&self.db, owner).await?,
            None => firemage_queries::all_networks(&self.db).await?,
        };
        let usage = self.network_usage(owner).await?;
        rows.into_iter().map(|row| view(row, &usage)).collect()
    }
    /// Resolves `name` as an id first, then as a network name.
    pub async fn network_row(
        &self,
        owner: Option<&str>,
        name: &str,
    ) -> anyhow::Result<networks::Model> {
        match owner {
            Some(owner) => firemage_queries::network(&self.db, owner, name).await,
            None => {
                let rows = firemage_queries::all_networks(&self.db).await?;
                rows.iter()
                    .find(|row| row.id == name)
                    .or_else(|| rows.iter().find(|row| row.name == name))
                    .cloned()
                    .ok_or_else(|| firemage_queries::NotFound("network").into())
            }
        }
    }
    pub async fn network(&self, owner: Option<&str>, name: &str) -> anyhow::Result<Network> {
        let row = self.network_row(owner, name).await?;
        view(row, &self.network_usage(owner).await?)
    }
    pub async fn create_network(&self, owner: &str, spec: NetworkSpec) -> anyhow::Result<Network> {
        spec.validate()?;
        firemage_wire::ensure_alias("network name", &spec.name)?;
        firemage_network::ensure_host_targets(&spec).await?;
        let _guard = self.lock("networks").await;
        self.ensure_gateway_unassigned(&spec).await?;
        let row = firemage_queries::insert_network(
            &self.db,
            owner,
            &spec.name,
            serde_json::to_string(&spec)?,
        )
        .await?;
        Ok(Network {
            id: row.id,
            vm_count: Some(0),
            spec,
        })
    }
    /// Replaces access policy live; topology changes still require an unused network.
    pub async fn update_network(
        &self,
        owner: &str,
        name: &str,
        spec: NetworkSpec,
    ) -> anyhow::Result<Network> {
        let runtime = self.clone();
        let (owner, name) = (owner.to_owned(), name.to_owned());
        crate::spawn_operation(async move { runtime.replace_network(&owner, &name, spec).await })
            .await?
    }
    pub async fn delete_network(&self, owner: &str, name: &str) -> anyhow::Result<()> {
        let _guard = self.lock("networks").await;
        let row = firemage_queries::network(&self.db, owner, name).await?;
        self.ensure_network_unused(owner, &row.id).await?;
        firemage_queries::delete_network(&self.db, owner, &row.id).await
    }
    pub(super) async fn ensure_network_unused(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        for vm in firemage_queries::vms(&self.db, Some(owner)).await? {
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            firemage_errors::ensure_state!(
                !spec.network.is_some_and(|n| n.network == id),
                "network is referenced by a VM"
            );
        }
        Ok(())
    }
}
