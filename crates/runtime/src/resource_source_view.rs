use crate::Runtime;
use firemage_wire::{OutboundRoute, RemoteResourceSource, ResourceSourceKind, ResourceSourceView};

impl Runtime {
    /// Published bytes remain shared; source routes are visible only to their credential owner.
    pub async fn resource_source_view(
        &self,
        owner: &str,
        kind: ResourceSourceKind,
        id: &str,
    ) -> anyhow::Result<Option<ResourceSourceView>> {
        kind.ensure_id(id)?;
        self.ensure_resource_owner(owner).await?;
        match kind {
            ResourceSourceKind::Kernel => {
                self.kernel(id).await?;
            }
            ResourceSourceKind::FileAsset => {
                firemage_queries::file_asset(&self.db, owner, id).await?;
            }
        }
        let Some(row) = firemage_queries::resource_source(&self.db, kind, id).await? else {
            return Ok(None);
        };
        firemage_errors::ensure_valid!(
            row.owner_id == owner,
            "catalog source belongs to another credential owner"
        );
        let source: RemoteResourceSource = serde_json::from_str(&row.source)?;
        let default_dns = match &source.connection.route {
            OutboundRoute::Direct => None,
            OutboundRoute::Proxy { proxy } => {
                let row = firemage_queries::upstream_proxy(&self.db, owner, proxy).await?;
                let proxy: firemage_wire::UpstreamProxy = serde_json::from_str(&row.spec)?;
                Some(proxy.dns)
            }
        };
        let observed_host_key =
            if matches!(kind, ResourceSourceKind::FileAsset) && source.auth.ssh.is_some() {
                let endpoint = url::Url::parse(&source.url)?;
                firemage_queries::asset_host_keys(&self.db, owner, id)
                    .await?
                    .into_iter()
                    .find(|key| {
                        endpoint
                            .host_str()
                            .is_some_and(|host| key.host.eq_ignore_ascii_case(host))
                            && key.port == i32::from(endpoint.port().unwrap_or(22))
                    })
                    .map(|key| -> anyhow::Result<_> {
                        Ok(firemage_wire::GitObservedHostKey {
                            host: key.host,
                            port: u16::try_from(key.port)?,
                            fingerprint: ssh_key::PublicKey::from_openssh(&key.public_key)?
                                .fingerprint(ssh_key::HashAlg::Sha256)
                                .to_string(),
                        })
                    })
                    .transpose()?
            } else {
                None
            };
        Ok(Some(ResourceSourceView {
            source_kind: if source.git.is_some() {
                firemage_wire::AssetSourceKind::Git
            } else {
                firemage_wire::AssetSourceKind::Url
            },
            auth: source.auth,
            git: source.git,
            resolved_commit: source.resolved_commit,
            observed_host_key,
            revision: u64::try_from(row.revision)?,
            url: firemage_redact::redact_url(&source.url.parse()?),
            sha256: source.sha256,
            effective_dns: source.connection.effective_dns(default_dns)?,
            connection: source.connection,
        }))
    }
}
