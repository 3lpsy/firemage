use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_wire::{Asset, Kernel, KernelAlias, VmSpec};

impl Runtime {
    pub fn kernel_name(&self, asset: &Asset) -> anyhow::Result<String> {
        let name = match asset {
            Asset::Kernel { name } => name.clone(),
            Asset::Local { path } => {
                firemage_errors::ensure_valid!(
                    path.parent() == Some(self.config.kernel_dir().as_path()),
                    "kernels must be selected from the configured kernel directory; import the kernel first"
                );
                path.file_name()
                    .and_then(|name| name.to_str())
                    .expected(firemage_errors::Kind::Invalid, "invalid kernel filename")?
                    .to_owned()
            }
            _ => {
                return Err(firemage_errors::invalid!(
                    "import the kernel into the kernel catalog before selecting it for a VM"
                ));
            }
        };
        firemage_wire::ensure_kernel_name(&name)?;
        Ok(name)
    }
    pub(crate) fn normalize_kernel(&self, spec: &mut VmSpec) -> anyhow::Result<()> {
        if let Some(asset) = &spec.kernel {
            let name = self.kernel_name(asset)?;
            firemage_kernels::Catalog::open(&self.config.kernel_dir())?.file(&name)?;
            spec.kernel = Some(Asset::Kernel { name });
        }
        Ok(())
    }
    pub async fn kernels(&self) -> anyhow::Result<Vec<Kernel>> {
        let _guard = self.lock("kernels").await;
        self.kernels_locked().await
    }
    // Callers hold the kernels lock across registration and catalog or VM changes.
    pub(crate) async fn kernels_locked(&self) -> anyhow::Result<Vec<Kernel>> {
        let kernels = self.kernel_files(true).await?;
        self.describe_kernels(kernels).await
    }
    pub(crate) async fn describe_kernels(
        &self,
        mut kernels: Vec<Kernel>,
    ) -> anyhow::Result<Vec<Kernel>> {
        let mut aliases = firemage_queries::kernel_aliases(&self.db).await?;
        let mut used = aliases.iter().map(|row| row.alias.clone()).collect();
        for kernel in &kernels {
            if !aliases.iter().any(|row| row.name == kernel.name) {
                let alias = firemage_runtime_catalog::available_alias(&kernel.name, &used);
                firemage_queries::set_kernel_alias(&self.db, &kernel.name, Some(&alias)).await?;
                used.insert(alias.clone());
                aliases.push(firemage_orm::kernel_aliases::Model {
                    name: kernel.name.clone(),
                    alias,
                });
            }
        }
        let counts = firemage_queries::kernel_usage_counts(&self.db).await?;
        for kernel in &mut kernels {
            kernel.alias = aliases
                .iter()
                .find(|alias| alias.name == kernel.name)
                .map(|alias| alias.alias.clone());
            kernel.vm_count = counts.get(&kernel.name).copied().unwrap_or_default()
                + counts
                    .get(
                        &self
                            .config
                            .kernel_dir()
                            .join(&kernel.name)
                            .to_string_lossy()
                            .into_owned(),
                    )
                    .copied()
                    .unwrap_or_default();
        }
        Ok(kernels)
    }
    pub async fn kernel(&self, name: &str) -> anyhow::Result<Kernel> {
        let _guard = self.lock("kernels").await;
        self.kernel_locked(name).await
    }
    pub(crate) async fn kernel_locked(&self, name: &str) -> anyhow::Result<Kernel> {
        firemage_wire::ensure_kernel_name(name)?;
        self.kernels_locked()
            .await?
            .into_iter()
            .find(|kernel| kernel.name == name)
            .ok_or_else(|| firemage_queries::NotFound("kernel").into())
    }
    /// Checks name and alias, streams `body` into the catalog without the `kernels` lock, then
    /// takes the lock to recheck the alias and publish under a name that must still be free.
    pub async fn upload_kernel(
        &self,
        name: &str,
        alias: &str,
        body: impl Into<crate::Upload>,
    ) -> anyhow::Result<Kernel> {
        firemage_wire::ensure_kernel_name(name)?;
        let catalog = firemage_kernels::Catalog::open(&self.config.kernel_dir())?;
        {
            let _guard = self.lock("kernels").await;
            self.ensure_kernel_alias_available_locked(name, alias)
                .await?;
            firemage_errors::ensure_state!(
                !catalog.list()?.iter().any(|kernel| kernel.name == name),
                "kernel already exists"
            );
        }
        let staged = catalog.stage(body.into()).await?;
        let _guard = self.lock("kernels").await;
        self.ensure_kernel_alias_available_locked(name, alias)
            .await?;
        let filename = name.to_owned();
        crate::spawn_blocking_operation(move || catalog.publish(&filename, staged.file)).await??;
        self.finish_kernel_locked(name, alias).await
    }
    pub(crate) async fn ensure_kernel_alias_available_locked(
        &self,
        name: &str,
        alias: &str,
    ) -> anyhow::Result<()> {
        KernelAlias {
            alias: Some(alias.into()),
        }
        .validate()?;
        self.kernels_locked().await?;
        let aliases = firemage_queries::kernel_aliases(&self.db).await?;
        let previous = aliases.iter().find(|row| row.name == name);
        firemage_wire::ensure_alias_change(
            "kernel alias",
            alias,
            previous.map(|row| row.alias.as_str()),
        )?;
        firemage_errors::ensure_state!(
            !aliases
                .iter()
                .any(|row| row.alias == alias && row.name != name),
            "kernel alias is already in use"
        );
        Ok(())
    }
    async fn finish_kernel_locked(&self, name: &str, alias: &str) -> anyhow::Result<Kernel> {
        if let Err(error) = firemage_queries::set_kernel_alias(&self.db, name, Some(alias)).await {
            firemage_kernels::Catalog::open(&self.config.kernel_dir())?
                .remove(name)
                .context("failed to remove kernel after alias registration failed")?;
            return Err(error);
        }
        self.kernel_locked(name).await
    }
    pub async fn alias_kernel(&self, name: &str, alias: &KernelAlias) -> anyhow::Result<Kernel> {
        let _guard = self.lock("kernels").await;
        alias.validate()?;
        self.kernel_locked(name).await?;
        let value = alias
            .alias
            .as_deref()
            .expected(firemage_errors::Kind::Invalid, "kernel alias is required")?;
        self.ensure_kernel_alias_available_locked(name, value)
            .await?;
        firemage_queries::set_kernel_alias(&self.db, name, Some(value)).await?;
        self.kernel_locked(name).await
    }
    pub async fn delete_kernel(&self, name: &str) -> anyhow::Result<()> {
        let _guard = self.lock("kernels").await;
        let kernel = self.kernel_locked(name).await?;
        firemage_errors::ensure_state!(
            kernel.vm_count == 0,
            "kernel is referenced by {} VM(s); change or delete those VM definitions first",
            kernel.vm_count
        );
        firemage_kernels::Catalog::open(&self.config.kernel_dir())?.remove(name)?;
        firemage_queries::set_kernel_alias(&self.db, name, None).await?;
        if let Some(source) = firemage_queries::resource_source(
            &self.db,
            firemage_wire::ResourceSourceKind::Kernel,
            name,
        )
        .await?
        {
            firemage_queries::set_resource_source(
                &self.db,
                firemage_wire::ResourceSourceKind::Kernel,
                name,
                &source.owner_id,
                Some(&source),
                None,
            )
            .await?;
        }
        *self.kernel_inventory.lock().await = None;
        Ok(())
    }
}
