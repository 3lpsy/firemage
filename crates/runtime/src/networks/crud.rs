use crate::Runtime;
use firemage_orm::networks;
use firemage_wire::{Network, NetworkSpec, VmSpec};

fn view(row: networks::Model) -> anyhow::Result<Network> {
    Ok(Network {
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
        rows.into_iter().map(view).collect()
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
        view(self.network_row(owner, name).await?)
    }
    pub async fn create_network(&self, owner: &str, spec: NetworkSpec) -> anyhow::Result<Network> {
        spec.validate()?;
        let _guard = self.lock("networks").await;
        let row = firemage_queries::insert_network(
            &self.db,
            owner,
            &spec.name,
            serde_json::to_string(&spec)?,
        )
        .await?;
        Ok(Network { id: row.id, spec })
    }
    /// Replaces a definition; anything but a rename requires that no VM references it.
    pub async fn update_network(
        &self,
        owner: &str,
        name: &str,
        spec: NetworkSpec,
    ) -> anyhow::Result<Network> {
        spec.validate()?;
        let _guard = self.lock("networks").await;
        let row = firemage_queries::network(&self.db, owner, name).await?;
        let mut previous: NetworkSpec = serde_json::from_str(&row.spec)?;
        previous.name.clone_from(&spec.name);
        if serde_json::to_value(&previous)? != serde_json::to_value(&spec)? {
            self.ensure_network_unused(owner, &row.id).await?;
        }
        let id = row.id.clone();
        firemage_queries::update_network(&self.db, row, serde_json::to_string(&spec)?).await?;
        Ok(Network { id, spec })
    }
    pub async fn delete_network(&self, owner: &str, name: &str) -> anyhow::Result<()> {
        let _guard = self.lock("networks").await;
        let row = firemage_queries::network(&self.db, owner, name).await?;
        self.ensure_network_unused(owner, &row.id).await?;
        firemage_queries::delete_network(&self.db, owner, &row.id).await
    }
    async fn ensure_network_unused(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        for vm in firemage_queries::vms(&self.db, Some(owner)).await? {
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            anyhow::ensure!(
                !spec.network.is_some_and(|n| n.network == id),
                "network is referenced by a VM"
            );
        }
        Ok(())
    }
}
