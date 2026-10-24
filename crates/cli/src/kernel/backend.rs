use crate::backend::Backend;
use firemage_wire::{Kernel, KernelAlias, KernelImport};

impl Backend {
    pub async fn kernels(&self) -> anyhow::Result<Vec<Kernel>> {
        match self {
            Self::Remote(client) => client.get("/v1/kernels").await,
            Self::Direct(direct) => direct.runtime().kernels().await,
        }
    }
    pub async fn kernel(&self, name: &str) -> anyhow::Result<Kernel> {
        match self {
            Self::Remote(_) => self
                .kernels()
                .await?
                .into_iter()
                .find(|kernel| kernel.name == name)
                .ok_or_else(|| anyhow::anyhow!("kernel not found")),
            Self::Direct(direct) => direct.runtime().kernel(name).await,
        }
    }
    pub async fn upload_kernel(
        &self,
        name: &str,
        alias: &str,
        bytes: Vec<u8>,
    ) -> anyhow::Result<Kernel> {
        match self {
            Self::Remote(client) => {
                let mut url = reqwest::Url::parse("https://localhost/")?;
                url.set_path(&format!("/v1/kernels/{name}/content"));
                url.query_pairs_mut().append_pair("alias", alias);
                let path = format!("{}?{}", url.path(), url.query().unwrap_or_default());
                client.put_bytes(&path, bytes).await
            }
            Self::Direct(direct) => {
                let kernel = direct.runtime().upload_kernel(name, alias, bytes).await?;
                direct.record("kernel.upload", name).await?;
                Ok(kernel)
            }
        }
    }
    pub async fn import_kernel(&self, input: KernelImport) -> anyhow::Result<Kernel> {
        match self {
            Self::Remote(client) => client.post("/v1/kernels/import", &input).await,
            Self::Direct(direct) => {
                let kernel = direct
                    .runtime()
                    .import_kernel(&direct.owner, &input)
                    .await?;
                direct.record("kernel.import", &input.name).await?;
                Ok(kernel)
            }
        }
    }
    pub async fn alias_kernel(&self, name: &str, update: KernelAlias) -> anyhow::Result<Kernel> {
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/kernels/{name}"), Some(&update))
                    .await
            }
            Self::Direct(direct) => {
                let kernel = direct.runtime().alias_kernel(name, &update).await?;
                direct.record("kernel.alias", name).await?;
                Ok(kernel)
            }
        }
    }
    pub async fn delete_kernel(&self, name: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                client.delete(&format!("/v1/kernels/{name}")).await?;
            }
            Self::Direct(direct) => {
                direct.runtime().delete_kernel(name).await?;
                direct.record("kernel.delete", name).await?;
            }
        }
        Ok(())
    }
}

impl Backend {
    pub async fn kernel_source(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<firemage_wire::ResourceSourceView>> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/kernels/{id}/source")).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .resource_source_view(
                        &direct.owner,
                        firemage_wire::ResourceSourceKind::Kernel,
                        id,
                    )
                    .await
            }
        }
    }
}
