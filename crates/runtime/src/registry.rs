use firemage_assets::{RegistryCredentials, RegistryOptions};
use firemage_vm_log_layer::vm_span;
use firemage_wire::{Asset, RegistryAccess, RegistryAuth, VmSpec};
use std::path::{Path, PathBuf};
use tracing::Instrument;

use crate::Runtime;

impl Runtime {
    pub(crate) async fn registry_options(
        &self,
        owner: &str,
        access: Option<&RegistryAccess>,
        connection: Option<&firemage_wire::OutboundConnection>,
    ) -> anyhow::Result<RegistryOptions> {
        let Some(access) = access else {
            return self.asset_options(owner, connection).await;
        };
        access.validate()?;
        let connection = connection.ok_or_else(|| {
            firemage_errors::invalid!(
                "registry connection must explicitly select Direct or an owned proxy"
            )
        })?;
        let (client, captured, _) = self
            .resource_client_captured(
                owner,
                connection,
                None,
                access.ca_secret.as_deref(),
                &access
                    .secret_names()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )
            .await
            .map_err(|_| {
                firemage_errors::invalid!(
                    "referenced registry secret is unavailable or registry route is invalid"
                )
            })?;
        let secret = |name: String| {
            let captured = &captured;
            async move { captured.value(&name).map(str::to_owned) }
        };
        let credentials = match &access.auth {
            Some(RegistryAuth::Basic {
                username,
                password_secret,
            }) => RegistryCredentials::Basic {
                username: username.clone(),
                password: secret(password_secret.clone()).await?,
            },
            Some(RegistryAuth::Bearer { token_secret }) => RegistryCredentials::Bearer {
                token: secret(token_secret.clone()).await?,
            },
            None => RegistryCredentials::Anonymous,
        };
        let ca_pem = match &access.ca_secret {
            Some(name) => Some(secret(name.clone()).await?),
            None => None,
        };
        let options = RegistryOptions {
            credentials,
            token_realm: access.token_realm.clone(),
            http_client: None,
            routed_client: Some(client),
            ca_pem,
            public_only: Some(self.private_hosts_resolver()),
            cache: None,
        };
        options.validate()?;
        Ok(options)
    }

    fn fence_vm_resource(&self, row: &firemage_orm::vms::Model, options: &mut RegistryOptions) {
        options.routed_client = options.routed_client.take().map(|client| {
            client.with_authorizer(std::sync::Arc::new(
                crate::resource_revision::VmResourceRevision::new(self, row),
            ))
        });
    }

    async fn asset_options(
        &self,
        owner: &str,
        connection: Option<&firemage_wire::OutboundConnection>,
    ) -> anyhow::Result<RegistryOptions> {
        match connection {
            Some(connection) => Ok(RegistryOptions {
                routed_client: Some(self.resource_client(owner, connection, None, &[]).await?),
                public_only: Some(self.private_hosts_resolver()),
                ..Default::default()
            }),
            None => Err(firemage_errors::invalid!(
                "remote asset connection must explicitly select Direct or an owned proxy"
            )),
        }
    }

    pub(crate) async fn validate_registry_dependencies(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        for asset in spec
            .kernel
            .iter()
            .chain(spec.rootfs.iter())
            .chain(spec.initrd.iter())
            .chain(spec.drives.iter().map(|drive| &drive.asset))
        {
            if let Asset::Oci { registry, .. } = asset {
                self.registry_options(owner, registry.as_ref(), asset.connection())
                    .await?;
            } else if let Some(connection) = asset.connection() {
                self.resource_client(owner, connection, None, &[]).await?;
            }
        }
        Ok(())
    }

    /// Builds one VM disk or boot file at `destination`, logged to the VM's log under disk.
    pub(crate) async fn materialize_asset(
        &self,
        row: &firemage_orm::vms::Model,
        asset: &Asset,
        destination: &Path,
        command_override: Option<&[String]>,
    ) -> anyhow::Result<PathBuf> {
        let file = destination
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let span = vm_span!(row.id, Disk, disk = %file, kind = asset_kind(asset));
        async {
            let started = std::time::Instant::now();
            let result =
                Box::pin(self.build_asset(row, asset, destination, command_override)).await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match &result {
                Ok(path) => {
                    let bytes = std::fs::metadata(path).map_or(0, |metadata| metadata.len());
                    tracing::info!(elapsed_ms, bytes, "disk image built");
                }
                Err(error) => tracing::error!(
                    elapsed_ms,
                    error = %format_args!("{error:#}"),
                    "disk image build failed"
                ),
            }
            result
        }
        .instrument(span)
        .await
    }

    async fn build_asset(
        &self,
        row: &firemage_orm::vms::Model,
        asset: &Asset,
        destination: &Path,
        command_override: Option<&[String]>,
    ) -> anyhow::Result<PathBuf> {
        let owner = row.owner_id.as_str();
        self.ensure_download_host(asset)?;
        let Asset::Oci {
            image, registry, ..
        } = asset
        else {
            let mut options = if matches!(asset, Asset::Remote { .. }) {
                self.asset_options(owner, asset.connection()).await?
            } else {
                RegistryOptions::default()
            };
            self.fence_vm_resource(row, &mut options);
            return firemage_assets::materialize_with_registry(
                asset,
                destination,
                &options,
                command_override,
            )
            .await;
        };
        let mut options = self
            .registry_options(owner, registry.as_ref(), asset.connection())
            .await?;
        self.fence_vm_resource(row, &mut options);
        options.cache = self.pull_cache().await;
        // The reference names the user's repository, so it stays at debug.
        tracing::debug!(%image, owner, "OCI pull");
        let result = firemage_assets::materialize_with_registry(
            asset,
            destination,
            &options,
            command_override,
        )
        .await;
        if let Some(cache) = options.cache {
            crate::image_cache::prune_after_pull(cache);
        }
        result
    }
}

fn asset_kind(asset: &Asset) -> &'static str {
    match asset {
        Asset::Kernel { .. } => "kernel",
        Asset::Local { .. } => "local",
        Asset::Remote { .. } => "remote",
        Asset::Oci { .. } => "oci",
    }
}

#[cfg(test)]
mod tests;
