use crate::{
    Vault,
    remote_cache::{Document, DocumentKey},
    remote_transport::VaultRequest,
    resolution_context::ResolutionContext,
};
use firemage_request_signing::{DependencyKind, ResolvedSecrets};
use firemage_wire::{ProviderSource, VaultKvEngine, VaultKvSource};
use std::collections::BTreeMap;

impl Vault {
    pub(crate) async fn resolve_remote(
        &self,
        context: &mut ResolutionContext,
        source: &VaultKvSource,
    ) -> anyhow::Result<String> {
        source
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        context.enter(DependencyKind::Provider, &source.provider)?;
        let result = self.read_document(context, source).await;
        context.active.pop();
        let document = result?;
        let value = document
            .fields
            .get(&source.field)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                firemage_errors::upstream!("Vault field is missing or is not a string")
            })?;
        Ok(value.to_owned())
    }

    async fn cached_document(
        &self,
        context: &mut ResolutionContext,
        key: &DocumentKey,
    ) -> anyhow::Result<Option<Document>> {
        if let Some(document) = context.documents.get(key).cloned() {
            return Ok(Some(document));
        }
        if let Some(document) = self.remote.cache.get(key).await {
            if self
                .ensure_current(&context.owner, &document.stamp)
                .await
                .is_ok()
            {
                context.merge(&document.stamp)?;
                context.documents.insert(key.clone(), document.clone());
                return Ok(Some(document));
            }
            self.remote.cache.remove(key).await;
        }
        Ok(None)
    }

    async fn read_document(
        &self,
        context: &mut ResolutionContext,
        source: &VaultKvSource,
    ) -> anyhow::Result<Document> {
        let row = firemage_queries::credential_provider(&self.db, &context.owner, &source.provider)
            .await?;
        context.capture(DependencyKind::Provider, &row.id, row.revision, &row.id)?;
        let ProviderSource::VaultKv(provider) = serde_json::from_str(&row.spec)? else {
            return Err(firemage_errors::invalid!(
                "selected provider does not produce Vault Secret values"
            ));
        };
        provider
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        let key = DocumentKey {
            owner: context.owner.clone(),
            refresh_generation: context.refresh_generation,
            provider: row.id,
            revision: row.revision,
            mount: source.mount.clone(),
            path: source.path.clone(),
            version: source.version,
            engine: match source.engine {
                VaultKvEngine::V1 => 1,
                VaultKvEngine::V2 => 2,
            },
        };
        if let Some(document) = self.cached_document(context, &key).await? {
            return Ok(document);
        }
        let request = self.vault_request(context, source, &provider).await?;
        let _fetcher = self.remote.cache.lock(&key).await;
        if let Some(document) = self.cached_document(context, &key).await? {
            return Ok(document);
        }
        let _slot = self.remote.slots.acquire().await?;
        self.ensure_current(&context.owner, &context.stamp).await?;
        let transport = self
            .remote
            .transport
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Vault remote transport is not configured"))?;
        let pending = transport.read(request);
        tokio::pin!(pending);
        let mut checks = tokio::time::interval(std::time::Duration::from_millis(500));
        let response = loop {
            tokio::select! {
                result = &mut pending => break result?,
                _ = checks.tick() => self.ensure_current(&context.owner, &context.stamp).await?,
            }
        };
        self.ensure_current(&context.owner, &context.stamp).await?;
        let data = match source.engine {
            VaultKvEngine::V1 => response.get("data"),
            VaultKvEngine::V2 => {
                let metadata = &response["data"]["metadata"];
                if !(metadata["destroyed"].as_bool() != Some(true)
                    && metadata["deletion_time"].as_str().is_none_or(str::is_empty))
                {
                    return Err(firemage_errors::upstream!(
                        "Vault version was deleted or destroyed"
                    ));
                };
                let version = metadata["version"]
                    .as_u64()
                    .filter(|version| *version > 0)
                    .ok_or_else(|| {
                        firemage_errors::upstream!("Vault response has no valid KV version")
                    })?;
                if !(source.version.is_none_or(|requested| requested == version)) {
                    return Err(firemage_errors::upstream!(
                        "Vault returned a different KV version"
                    ));
                };
                response["data"].get("data")
            }
        }
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| firemage_errors::upstream!("Vault response has no object data"))?;
        context.limit_ttl(provider.cache_ttl_seconds);
        let document = Document {
            fields: data.clone(),
            stamp: context.stamp.clone(),
        };
        self.remote
            .cache
            .insert(key.clone(), document.clone())
            .await;
        context.documents.insert(key, document.clone());
        Ok(document)
    }

    async fn vault_request(
        &self,
        context: &mut ResolutionContext,
        source: &VaultKvSource,
        provider: &firemage_wire::VaultProvider,
    ) -> anyhow::Result<VaultRequest> {
        let mut url = url::Url::parse(&provider.address)?;
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| firemage_errors::invalid!("invalid Vault origin"))?;
            segments.clear().push("v1");
            for segment in source.mount.split('/') {
                segments.push(segment);
            }
            if source.engine == VaultKvEngine::V2 {
                segments.push("data");
            }
            for segment in source.path.split('/') {
                segments.push(segment);
            }
        }
        if let Some(version) = source.version {
            url.query_pairs_mut()
                .append_pair("version", &version.to_string());
        }
        let token =
            firemage_redact::Secret::new(self.resolve_name(context, &provider.token_secret).await?);
        let destination_ca = match &provider.ca_secret {
            Some(name) => Some(firemage_redact::Secret::new(
                self.resolve_name(context, name).await?,
            )),
            None => None,
        };
        let mut policy = firemage_outbound::ClientPolicy {
            timeout: std::time::Duration::from_secs(15),
            ..Default::default()
        };
        let mut values = BTreeMap::new();
        let mut delegated_hosts = firemage_wire::DelegatedHosts::default();
        if let firemage_wire::OutboundRoute::Proxy { proxy: id } = &provider.connection.route {
            context.enter(DependencyKind::Proxy, id)?;
            let row = firemage_queries::upstream_proxy(&self.db, &context.owner, id).await?;
            context.capture(DependencyKind::Proxy, &row.id, row.revision, &row.id)?;
            let mut proxy: firemage_wire::UpstreamProxy = serde_json::from_str(&row.spec)?;
            if let Some(name) = &row.ca_secret {
                proxy.ca_pem = Some(self.resolve_name(context, name).await?);
            }
            for name in proxy
                .username
                .iter()
                .chain(proxy.password.iter())
                .filter_map(|value| value.secret_name())
            {
                values.insert(
                    name.to_owned(),
                    firemage_redact::Secret::new(self.resolve_name(context, name).await?),
                );
            }
            proxy.validate()?;
            policy.proxy = Some(proxy);
            policy.require_proxy = true;
            if !self.remote.dns_delegations.is_empty() {
                let owner = firemage_queries::user(&self.db, &context.owner).await?;
                delegated_hosts = firemage_wire::DelegatedHosts::granted(
                    &self.remote.dns_delegations,
                    &firemage_wire::OwnerRef {
                        id: &owner.id,
                        username: &owner.username,
                    },
                    &firemage_wire::ProxyRef {
                        id: &row.id,
                        alias: &row.alias,
                    },
                );
            }
            context.active.pop();
        }
        let dns = provider
            .connection
            .effective_dns(policy.proxy.as_ref().map(|proxy| proxy.dns))?;
        Ok(VaultRequest {
            delegated_hosts,
            url,
            token,
            namespace: provider.namespace.clone(),
            destination_ca,
            policy,
            dns,
            credentials: ResolvedSecrets {
                values,
                stamp: context.stamp.clone(),
            },
        })
    }
}
