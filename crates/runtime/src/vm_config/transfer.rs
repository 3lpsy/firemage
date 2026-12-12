use super::ImportOptions;
use crate::Runtime;
use firemage_errors::ExpectedContext;
use firemage_wire::{
    Asset, ConfigAttachment, ConfigReference, VmConfigDocument, VmConfigPreview, VmSpec,
};

impl Runtime {
    /// Portable TOML of one VM; `allow_local` keeps `Asset::Local` disks (manifest export).
    pub async fn export_vm_config(
        &self,
        owner: &str,
        id: &str,
        allow_local: bool,
    ) -> anyhow::Result<String> {
        let _vm = self.lock(id).await;
        let _assets = self.lock("file-assets").await;
        let _kernels = self.lock("kernels").await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
        let kernel_alias = if let Some(kernel) = spec.kernel.take() {
            let name = self.kernel_name(&kernel)?;
            self.kernels_locked().await?;
            let aliases = firemage_queries::kernel_aliases(&self.db).await?;
            Some(
                aliases
                    .iter()
                    .find(|item| item.name == name)
                    .expected(
                        firemage_errors::Kind::Conflict,
                        format!("assign an alias to kernel {name} before exporting"),
                    )?
                    .alias
                    .clone(),
            )
        } else {
            None
        };
        let mut attachments = Vec::new();
        for attachment in std::mem::take(&mut spec.attachments) {
            let asset = firemage_queries::file_asset(&self.db, owner, &attachment.asset_id).await?;
            attachments.push(ConfigAttachment {
                attachment_id: None,
                refresh: attachment.refresh,
                install: attachment.install,
                directory_mode: attachment.directory_mode,
                alias: asset.alias,
                destination: attachment.destination,
                uid: attachment.uid,
                gid: attachment.gid,
                mode: attachment.mode,
            });
        }
        let userdata_alias = match spec.userdata_asset.take() {
            Some(id) => Some(
                firemage_queries::file_asset(&self.db, owner, &id)
                    .await?
                    .alias,
            ),
            None => None,
        };
        let mut egress_policy_aliases = Vec::new();
        for policy_id in std::mem::take(&mut spec.egress_policies).into_vec() {
            egress_policy_aliases.push(
                firemage_queries::egress_policy(&self.db, owner, &policy_id)
                    .await?
                    .alias,
            );
        }
        if let Some(network) = &mut spec.network {
            network.network = firemage_queries::network(&self.db, owner, &network.network)
                .await?
                .name;
        }
        let mut mounts = Vec::new();
        for attachment in std::mem::take(&mut spec.mounts) {
            let mount =
                firemage_queries::mount_for_use(&self.db, owner, &attachment.mount_id, false)
                    .await?;
            mounts.push(firemage_wire::ConfigMount {
                name: mount.name,
                guest_path: attachment.guest_path,
                direction: attachment.direction,
                read_only: attachment.read_only,
                startup: attachment.startup,
                permissions: attachment.permissions,
            });
        }
        let mut services = Vec::new();
        for attachment in std::mem::take(&mut spec.services) {
            let map =
                firemage_queries::service_map(&self.db, owner, &attachment.service_map_id).await?;
            let definition: firemage_wire::ServiceMapDefinition = serde_json::from_str(&map.spec)?;
            let route = definition
                .routes
                .iter()
                .find(|route| route.id == attachment.route_id)
                .expected(firemage_errors::Kind::Conflict, "service route not found")?;
            services.push(firemage_wire::ConfigServiceAttachment {
                name: map.alias,
                route: route.name.clone(),
            });
        }
        self.export_resource_connections(owner, &mut spec).await?;
        let document = VmConfigDocument {
            services,
            mounts,
            version: 1,
            kernel_alias,
            egress_policy_aliases: egress_policy_aliases.into(),
            userdata_alias,
            attachments,
            vm: spec,
        };
        document.ensure_portable(allow_local)?;
        tracing::debug!(vm = id, log_source = "config", "vm config exported");
        Ok(toml::to_string_pretty(&document)?)
    }

    /// Resolves aliases to catalog ids and validates the result against this owner's library.
    pub async fn resolve_vm_document(
        &self,
        owner: &str,
        mut doc: VmConfigDocument,
        existing: Option<&str>,
        options: ImportOptions,
    ) -> anyhow::Result<(VmSpec, VmConfigPreview)> {
        doc.ensure_portable(options.allow_local)?;
        let previous = match existing {
            Some(id) => Some(serde_json::from_str::<VmSpec>(
                &firemage_queries::vm(&self.db, owner, id).await?.spec,
            )?),
            None => None,
        };
        let mut references = Vec::new();
        references.extend(self.import_resource_connections(owner, &mut doc.vm).await?);
        doc.vm.services = self
            .resolve_service_attachments(owner, &doc.services)
            .await?;
        references.extend(
            doc.services
                .iter()
                .map(|service| reference("Service", &service.name)),
        );
        let mounts = firemage_queries::mounts_available(&self.db, owner).await?;
        for attachment in &doc.mounts {
            let mut matching = mounts.iter().filter(|mount| mount.name == attachment.name);
            let mount = matching
                .next()
                .expected(firemage_errors::Kind::Invalid, "mount reference not found")?;
            firemage_errors::ensure_valid!(matching.next().is_none(), "ambiguous mount reference");
            doc.vm.mounts.push(attachment.resolve(mount.id.clone()));
            references.push(reference("Mount", &attachment.name));
        }
        let mut policy_ids = Vec::new();
        for alias in doc.egress_policy_aliases.iter() {
            let policies = firemage_queries::egress_policies(&self.db, Some(owner)).await?;
            let policy = policies
                .iter()
                .find(|policy| &policy.alias == alias)
                .expected(firemage_errors::Kind::Invalid, {
                    format!("egress policy alias {alias:?} was not found in this owner's library")
                })?;
            policy_ids.push(policy.id.clone());
            references.push(reference("Egress policy", alias));
            let definition: firemage_wire::EgressPolicy = serde_json::from_str(&policy.spec)?;
            for proxy_id in definition.proxy_references() {
                let proxy = firemage_queries::upstream_proxy(&self.db, owner, proxy_id).await?;
                references.push(reference("Upstream proxy", &proxy.alias));
            }
        }
        doc.vm.egress_policies = policy_ids.into();
        if let Some(alias) = &doc.kernel_alias {
            self.kernels().await?;
            let aliases = firemage_queries::kernel_aliases(&self.db).await?;
            let kernel = aliases.iter().find(|item| &item.alias == alias).expected(
                firemage_errors::Kind::Invalid,
                format!(
                    "kernel alias {alias:?} was not found; add it in Kernels or edit this reference"
                ),
            )?;
            doc.vm.kernel = Some(Asset::Kernel {
                name: kernel.name.clone(),
            });
            references.push(reference("Kernel", alias));
        }
        let assets = firemage_queries::file_assets(&self.db, owner).await?;
        let asset_id = |alias: &str| {
            assets
                .iter()
                .find(|asset| asset.alias == alias)
                .map(|asset| asset.id.clone())
                .expected(firemage_errors::Kind::Invalid, {
                    format!("asset alias {alias:?} was not found in this owner's library")
                })
        };
        for attachment in &doc.attachments {
            doc.vm
                .attachments
                .push(attachment.resolve(asset_id(&attachment.alias)?));
            references.push(reference("Asset", &attachment.alias));
        }
        if let Some(alias) = &doc.userdata_alias {
            doc.vm.userdata_asset = Some(asset_id(alias)?);
            references.push(reference("Userdata asset", alias));
        }
        if let Some(net) = &mut doc.vm.network {
            let network = firemage_queries::network_by_name(&self.db, owner, &net.network).await?;
            references.push(reference("Network", &network.name));
            net.network = network.id;
            if existing.is_none() && !options.keep_address {
                *net =
                    firemage_wire::NetworkAttachment::unassigned(std::mem::take(&mut net.network));
            }
        }
        self.normalize_kernel(&mut doc.vm)?;
        self.ensure_isolation_policy(&doc.vm)?;
        // Checks and the preview use a non-binding assignment; define or edit assigns under the lock.
        let checked = {
            let _networks = self.lock("networks").await;
            let mut checked = doc.vm.clone();
            self.assign_network_identity(owner, &mut checked, previous.as_ref(), existing)
                .await?;
            self.validate_dependencies(owner, &checked).await?;
            if let Some(net) = &checked.network {
                self.ensure_network_address_available(owner, net, existing)
                    .await?;
            }
            checked
        };
        let mut secrets = std::collections::BTreeSet::new();
        firemage_wire::secret_references(&serde_json::to_value(&doc.vm)?, &mut secrets);
        references.extend(secrets.iter().map(|alias| reference("Secret", alias)));
        let preview = VmConfigPreview {
            name: doc.vm.name.clone(),
            references,
            address: checked.network.as_ref().map(|net| {
                net.addresses()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            }),
        };
        Ok((doc.vm, preview))
    }
}
fn reference(kind: &str, alias: &str) -> ConfigReference {
    ConfigReference {
        kind: kind.into(),
        alias: alias.into(),
    }
}
