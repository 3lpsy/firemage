use crate::Runtime;
use firemage_wire::{Kernel, KernelImport};

impl Runtime {
    pub async fn import_kernel(&self, owner: &str, input: &KernelImport) -> anyhow::Result<Kernel> {
        input.validate()?;
        anyhow::ensure!(
            input.connection.is_some(),
            "import connection must explicitly select Direct or an owned proxy"
        );
        self.ensure_resource_owner(owner).await?;
        let is_direct =
            owner == firemage_queries::DIRECT_OWNER_ID && self.local_resource_actor.is_some();
        anyhow::ensure!(
            is_direct || firemage_queries::user(&self.db, owner).await?.admin,
            "kernel imports require an administrator"
        );
        let revision = {
            let _guard = self.lock("kernels").await;
            self.ensure_kernel_alias_available_locked(&input.name, &input.alias)
                .await?;
            let exists = self
                .kernels_locked()
                .await?
                .iter()
                .any(|kernel| kernel.name == input.name);
            anyhow::ensure!(
                !exists || input.reimport,
                "kernel already exists; request explicit reimport"
            );
            std::sync::Arc::new(
                crate::resource_revision::CatalogResourceRevision::capture(
                    self,
                    firemage_wire::ResourceSourceKind::Kernel,
                    &input.name,
                )
                .await?,
            )
        };
        let source =
            input
                .connection
                .clone()
                .map(|connection| firemage_wire::RemoteResourceSource {
                    auth: Default::default(),
                    git: None,
                    resolved_commit: None,
                    url: input.url.clone(),
                    sha256: (!input.sha256.is_empty()).then(|| input.sha256.clone()),
                    connection,
                });
        let (client, publication) = match &source {
            Some(source) => {
                let (client, _, publication) = self
                    .resource_client_captured(owner, &source.connection, None, None, &[])
                    .await?;
                (
                    Some(client.with_authorizer(revision.clone())),
                    Some(publication),
                )
            }
            None => (None, None),
        };
        let catalog = firemage_kernels::Catalog::open(&self.config.kernel_dir())?;
        let file = if let Some(client) = &client {
            firemage_kernels::fetch_routed(&catalog, input, client).await?
        } else {
            anyhow::bail!("kernel import requires an explicit outbound connection");
        };
        let _guard = self.lock("kernels").await;
        self.ensure_kernel_alias_available_locked(&input.name, &input.alias)
            .await?;
        if let Some(client) = &client {
            client.ensure_authorized().await?;
        }
        let previous = catalog
            .list()?
            .into_iter()
            .any(|kernel| kernel.name == input.name);
        if previous {
            anyhow::ensure!(
                input.reimport,
                "kernel already exists; request explicit reimport"
            );
            let old = catalog.file(&input.name)?;
            let fresh = file.reopen()?;
            crate::spawn_blocking_operation(move || ensure_same_kernel(old, fresh)).await??;
            if let Some(client) = &client {
                client.ensure_authorized().await?;
            }
        } else {
            catalog.publish(&input.name, file)?;
        }
        if let Err(error) = firemage_queries::register_kernel_source(
            &self.db,
            owner,
            &input.name,
            &input.alias,
            revision.expected(),
            source.as_ref(),
            publication.as_ref(),
        )
        .await
        {
            if !previous {
                catalog.remove(&input.name)?;
            }
            return Err(error);
        }
        self.kernel_locked(&input.name).await
    }
}

fn ensure_same_kernel(mut old: std::fs::File, mut fresh: std::fs::File) -> anyhow::Result<()> {
    use std::io::Read;
    anyhow::ensure!(
        old.metadata()?.len() == fresh.metadata()?.len(),
        "kernel bytes changed; import under a new name"
    );
    let mut left = [0u8; 65536];
    let mut right = [0u8; 65536];
    loop {
        let size = old.read(&mut left)?;
        if size == 0 {
            break;
        }
        fresh.read_exact(&mut right[..size])?;
        anyhow::ensure!(
            left[..size] == right[..size],
            "kernel bytes changed; import under a new name"
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/kernel_import_tests.rs"]
mod tests;
