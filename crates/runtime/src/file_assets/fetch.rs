use crate::Runtime;
use firemage_wire::RemoteResourceSource;
use std::sync::Arc;

pub(super) struct Fetched {
    pub source: RemoteResourceSource,
    pub download: firemage_catalog_files::Download,
    pub publication: firemage_queries::ResourceAuthorization,
    pub client: firemage_outbound::RoutedClient,
    pub host_keys: Option<Vec<firemage_orm::asset_host_keys::Model>>,
    // The temporary path uses this directory's fd; drop it only after the download.
    pub catalog: firemage_catalog_files::Directory,
}
impl Runtime {
    pub(super) async fn fetch_asset_source(
        &self,
        owner: &str,
        id: &str,
        mut source: RemoteResourceSource,
        revision: Option<Arc<crate::resource_revision::CatalogResourceRevision>>,
        reset: bool,
        cancellation: Option<tokio_util::sync::CancellationToken>,
    ) -> anyhow::Result<Fetched> {
        source.validate()?;
        let (mut client, secrets, publication) = self
            .resource_client_captured(
                owner,
                &source.connection,
                None,
                None,
                &source.auth.secret_names(),
            )
            .await?;
        if let Some(revision) = revision {
            client = client.with_authorizer(revision);
        }
        if let Some(cancellation) = cancellation {
            client = client.with_authorizer(Arc::new(Cancellation(cancellation)));
        }
        let catalog = self.file_catalog()?;
        let mut host_keys = None;
        let download = if let Some(git) = &source.git {
            let trust = Arc::new(super::trust::Trust {
                runtime: self.clone(),
                owner: owner.into(),
                asset: id.into(),
                policy: source
                    .auth
                    .ssh
                    .as_ref()
                    .map_or(Default::default(), |auth| auth.host_key.clone()),
                reset,
                pending: Default::default(),
                client: client.clone(),
            });
            let output = firemage_asset_git::fetch(
                source.url.clone(),
                git.clone(),
                firemage_asset_git::FetchContext {
                    client: client.clone(),
                    auth: source.auth.clone(),
                    secrets,
                    trust: trust.clone(),
                    maximum_bytes: self.config.asset_max_bytes(),
                    maximum_duration: std::time::Duration::from_secs(600),
                },
                catalog.temporary()?,
            )
            .await
            // The chain holds Firemage-authored causes and libgit2's class, never remote text.
            .inspect_err(|error| {
                tracing::warn!(
                    owner,
                    asset = id,
                    error = %format_args!("{error:#}"),
                    "Git asset fetch failed"
                );
            })?;
            source.resolved_commit = Some(output.resolved_commit);
            if reset {
                host_keys = Some(trust.pending.lock().expect("Git host keys").clone());
            }
            firemage_catalog_files::Download {
                file: output.file,
                size_bytes: output.size_bytes,
                sha256: output.sha256,
            }
        } else {
            let auth = firemage_asset_http::AssetRequestAuth::new(
                &source.url,
                source.auth.clone(),
                secrets,
            )?;
            catalog
                .download_authenticated(&source.url, source.sha256.as_deref(), &client, Some(&auth))
                .await?
        };
        client.ensure_authorized().await?;
        Ok(Fetched {
            source,
            download,
            publication,
            client,
            host_keys,
            catalog,
        })
    }
}
struct Cancellation(tokio_util::sync::CancellationToken);
#[async_trait::async_trait]
impl firemage_outbound::ConnectionAuthorizer for Cancellation {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.0.is_cancelled(), "asset refresh cancelled");
        Ok(())
    }
}
