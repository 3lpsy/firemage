use crate::Runtime;
use firemage_wire::{Kernel, KernelImport};

impl Runtime {
    pub async fn import_kernel(&self, owner: &str, input: &KernelImport) -> anyhow::Result<Kernel> {
        firemage_trace_context::operation_result(
            firemage_trace_context::Operation::AssetImport,
            self.import_kernel_unit(owner, input),
        )
        .await
    }

    async fn import_kernel_unit(
        &self,
        owner: &str,
        input: &KernelImport,
    ) -> anyhow::Result<Kernel> {
        input.validate()?;
        firemage_errors::ensure_valid!(
            input.connection.is_some(),
            "import connection must explicitly select Direct or an owned proxy"
        );
        self.ensure_resource_owner(owner).await?;
        let is_direct =
            owner == firemage_queries::DIRECT_OWNER_ID && self.local_resource_actor.is_some();
        firemage_errors::ensure_permitted!(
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
            firemage_errors::ensure_state!(
                !exists || input.reimport,
                "kernel already exists; request explicit reimport"
            );
            std::sync::Arc::new(
                firemage_runtime_catalog::CatalogResourceRevision::capture(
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
            return Err(firemage_errors::invalid!(
                "kernel import requires an explicit outbound connection"
            ));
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
        // An explicit reimport with new bytes replaces them under the same name and alias;
        // `replaced` keeps the old bytes open so a failed registration can put them back.
        let mut replaced = None;
        if previous {
            firemage_errors::ensure_state!(
                input.reimport,
                "kernel already exists; request explicit reimport"
            );
            let old = catalog.file(&input.name)?;
            let kept = old.try_clone()?;
            let fresh = file.reopen()?;
            let same =
                crate::spawn_blocking_operation(move || is_same_kernel(old, fresh)).await??;
            if let Some(client) = &client {
                client.ensure_authorized().await?;
            }
            if !same {
                catalog.replace(&input.name, file)?;
                replaced = Some(kept);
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
            } else if let Some(old) = replaced {
                let name = input.name.clone();
                crate::spawn_blocking_operation(move || restore(&catalog, &name, old)).await??;
            }
            return Err(error);
        }
        self.kernel_locked(&input.name).await
    }
}

fn is_same_kernel(mut old: std::fs::File, mut fresh: std::fs::File) -> anyhow::Result<bool> {
    use std::io::Read;
    if old.metadata()?.len() != fresh.metadata()?.len() {
        return Ok(false);
    }
    let mut left = [0u8; 65536];
    let mut right = [0u8; 65536];
    loop {
        let size = old.read(&mut left)?;
        if size == 0 {
            return Ok(true);
        }
        fresh.read_exact(&mut right[..size])?;
        if left[..size] != right[..size] {
            return Ok(false);
        }
    }
}

// Copies the replaced bytes from their still-open file back over the failed replacement.
fn restore(
    catalog: &firemage_kernels::Catalog,
    name: &str,
    mut old: std::fs::File,
) -> anyhow::Result<()> {
    use std::io::Seek;
    let mut staged = catalog.temporary()?;
    old.rewind()?;
    std::io::copy(&mut old, staged.as_file_mut())?;
    catalog.replace(name, staged)
}

#[cfg(test)]
mod tests;
