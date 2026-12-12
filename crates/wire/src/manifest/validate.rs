use super::ManifestDocument;
use crate::{VmKind, ensure_asset_alias, ensure_guest_path, ensure_kernel_name, ensure_name};
use std::collections::BTreeSet;

/// Entries per section; VM documents are capped at 1 MiB each like a config import.
pub const MANIFEST_MAX_ENTRIES: usize = 256;
pub const MANIFEST_MAX_OUTPUTS: usize = 64;
const VM_MAX_BYTES: usize = 1024 * 1024;

fn unique<'a>(
    kind: &str,
    values: impl IntoIterator<Item = &'a str>,
) -> anyhow::Result<BTreeSet<&'a str>> {
    let mut set = BTreeSet::new();
    for value in values {
        firemage_errors::ensure_valid!(set.insert(value), "duplicate {kind} {value:?}");
    }
    Ok(set)
}
fn ensure_entries(section: &str, count: usize) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        count <= MANIFEST_MAX_ENTRIES,
        "{section} exceeds {MANIFEST_MAX_ENTRIES} entries"
    );
    Ok(())
}
/// An import source: an HTTPS URL pinned by a hexadecimal SHA-256 digest, so the runtime
/// never fetches a manifest artifact it cannot verify.
pub fn ensure_import_source(
    what: &str,
    url: Option<&str>,
    sha256: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(url) = url {
        let parsed =
            url::Url::parse(url).map_err(|_| firemage_errors::invalid!("{what}: invalid url"))?;
        firemage_errors::ensure_valid!(parsed.scheme() == "https", "{what}: url must use https");
        firemage_errors::ensure_valid!(sha256.is_some(), "{what}: url needs a sha256");
    }
    if let Some(hash) = sha256 {
        firemage_errors::ensure_valid!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "{what}: sha256 must be 64 hexadecimal characters"
        );
    }
    Ok(())
}
/// Every `secret`/`*_secret` string in a JSON-encoded document.
pub fn secret_references(value: &serde_json::Value, names: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, value) in fields {
                if (key == "secret" || key.ends_with("_secret"))
                    && let Some(name) = value.as_str()
                {
                    names.insert(name.into());
                } else {
                    secret_references(value, names);
                }
            }
        }
        serde_json::Value::Array(values) => values.iter().for_each(|v| secret_references(v, names)),
        _ => {}
    }
}

impl ManifestDocument {
    /// Secret names referenced by proxies, policies and VM specs.
    pub fn secret_references(&self) -> anyhow::Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for asset in &self.assets {
            names.extend(asset.auth.secret_names());
        }
        for map in &self.service_maps {
            names.extend(map.secret_names().into_iter().map(str::to_owned));
        }
        for provider in &self.credential_providers {
            secret_references(&serde_json::to_value(provider)?, &mut names);
        }
        for proxy in &self.upstream_proxies {
            secret_references(&serde_json::to_value(proxy)?, &mut names);
        }
        for policy in &self.egress {
            secret_references(&serde_json::to_value(&policy.policy)?, &mut names);
        }
        for vm in &self.vms {
            secret_references(&serde_json::to_value(&vm.config.vm)?, &mut names);
        }
        Ok(names)
    }
    /// Shapes, uniqueness, cross references and size caps; `allow_local` admits
    /// `Asset::Local` disks (direct manifests). Referenced secrets must be declared.
    pub fn validate(&self, allow_local: bool) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            self.version == 1,
            "unsupported manifest version {}; expected version = 1",
            self.version
        );
        for (section, count) in [
            ("identities", self.identities.len()),
            ("server_trust", self.server_trust.len()),
            ("identity_bindings", self.identity_bindings.len()),
            ("service_maps", self.service_maps.len()),
            ("mounts", self.mounts.len()),
            ("credential_providers", self.credential_providers.len()),
            ("kernels", self.kernels.len()),
            ("assets", self.assets.len()),
            ("secrets", self.secrets.len()),
            ("secret_sources", self.secret_sources.len()),
            ("networks", self.networks.len()),
            ("upstream_proxies", self.upstream_proxies.len()),
            ("egress", self.egress.len()),
            ("vms", self.vms.len()),
        ] {
            ensure_entries(section, count)?;
        }
        self.ensure_credentials()?;
        self.credential_bootstrap()?;
        unique(
            "service map alias",
            self.service_maps.iter().map(|m| m.alias.as_str()),
        )?;
        for map in &self.service_maps {
            map.ensure_valid()
                .map_err(|error| firemage_errors::invalid!("{error}"))?;
        }
        unique("mount name", self.mounts.iter().map(|m| m.name.as_str()))?;
        unique(
            "credential provider name",
            self.credential_providers.iter().map(|m| m.name.as_str()),
        )?;
        for mount in &self.mounts {
            mount
                .ensure_valid()
                .map_err(|error| firemage_errors::invalid!("{error}"))?;
        }
        for provider in &self.credential_providers {
            provider.validate()?;
        }
        for kernel in &self.kernels {
            if let Some(connection) = &kernel.connection {
                connection.validate()?;
                firemage_errors::ensure_valid!(
                    kernel.url.is_some(),
                    "kernel connection requires a remote source"
                );
            }
            ensure_kernel_name(&kernel.name)?;
            ensure_asset_alias(&kernel.alias)?;
            ensure_import_source(
                &format!("kernel {}", kernel.name),
                kernel.url.as_deref(),
                kernel.sha256.as_deref(),
            )?;
        }
        for asset in &self.assets {
            asset.validate()?;
        }
        for name in &self.secrets {
            ensure_name(name)?;
        }
        for network in &self.networks {
            network.validate()?;
        }
        for proxy in &self.upstream_proxies {
            proxy.validate()?;
        }
        for policy in &self.egress {
            ensure_asset_alias(&policy.alias)?;
            self.ensure_policy_credentials(&policy.policy)?;
            policy.policy.ensure_no_inline_upstreams()?;
            for alias in policy.policy.proxy_references() {
                ensure_asset_alias(alias)?;
            }
        }
        unique("kernel name", self.kernels.iter().map(|k| k.name.as_str()))?;
        let kernel_aliases = unique(
            "kernel alias",
            self.kernels.iter().map(|k| k.alias.as_str()),
        )?;
        let asset_aliases = unique("asset alias", self.assets.iter().map(|a| a.alias.as_str()))?;
        let networks = unique(
            "network name",
            self.networks.iter().map(|n| n.name.as_str()),
        )?;
        unique(
            "upstream proxy alias",
            self.upstream_proxies.iter().map(|p| p.alias.as_str()),
        )?;
        let policies = unique("egress alias", self.egress.iter().map(|p| p.alias.as_str()))?;
        let secrets = unique("secret name", self.secrets.iter().map(String::as_str))?;
        unique(
            "VM name",
            self.vms.iter().map(|vm| vm.config.vm.name.as_str()),
        )?;
        let mut service_bindings = BTreeSet::new();
        for vm in &self.vms {
            let doc = &vm.config;
            let name = &doc.vm.name;
            firemage_errors::ensure_valid!(
                serde_json::to_vec(doc)?.len() <= VM_MAX_BYTES,
                "VM {name} exceeds 1 MiB"
            );
            for service in &doc.services {
                service.ensure_valid()?;
                let map = self
                    .service_maps
                    .iter()
                    .find(|map| map.alias == service.name)
                    .ok_or_else(|| {
                        firemage_errors::invalid!(
                            "VM {name} references unknown service map {:?}",
                            service.name
                        )
                    })?;
                firemage_errors::ensure_valid!(
                    map.routes.iter().any(|route| route.name == service.route),
                    "VM {name} references unknown service route {:?}",
                    service.route
                );
                firemage_errors::ensure_valid!(
                    service_bindings.insert((&service.name, &service.route)),
                    "service route can target only one VM"
                );
            }
            doc.ensure_portable(allow_local)?;
            // Portable aliases have no catalog IDs until apply; preserve their attachment
            // shape for structural validation, including SOCKS and run overrides.
            let mut spec = doc.vm.clone();
            if doc.userdata_alias.is_some() {
                spec.userdata_asset = Some("00000000-0000-4000-8000-000000000000".into());
            }
            spec.attachments = doc
                .attachments
                .iter()
                .enumerate()
                .map(|(index, attachment)| {
                    attachment.resolve(format!("00000000-0000-4000-8000-{index:012x}"))
                })
                .collect();
            spec.egress_policies = (0..doc.egress_policy_aliases.len())
                .map(|index| format!("00000000-0000-4000-8000-{index:012x}"))
                .collect::<Vec<_>>()
                .into();
            spec.validate()?;
            if let Some(alias) = &doc.kernel_alias {
                firemage_errors::ensure_valid!(
                    kernel_aliases.contains(alias.as_str()),
                    "VM {name} references unknown kernel alias {alias:?}"
                );
            }
            let aliases = doc.attachments.iter().map(|a| &a.alias);
            for alias in aliases.chain(&doc.userdata_alias) {
                firemage_errors::ensure_valid!(
                    asset_aliases.contains(alias.as_str()),
                    "VM {name} references unknown asset alias {alias:?}"
                );
            }
            if let Some(alias) = &doc.userdata_alias {
                firemage_errors::ensure_valid!(
                    !self
                        .assets
                        .iter()
                        .any(|asset| asset.alias == *alias && asset.git.is_some()),
                    "Git assets cannot be used as userdata"
                );
            }
            if let Some(net) = &doc.vm.network {
                firemage_errors::ensure_valid!(
                    networks.contains(net.network.as_str()),
                    "VM {name} references unknown network {:?}",
                    net.network
                );
            }
            for alias in doc.egress_policy_aliases.iter() {
                firemage_errors::ensure_valid!(
                    policies.contains(alias.as_str()),
                    "VM {name} references unknown egress policy {alias:?}"
                );
            }
            firemage_errors::ensure_valid!(
                vm.overrides.is_none() || doc.vm.kind() == VmKind::Job,
                "VM {name}: run overrides require kind = \"job\""
            );
            if let Some(overrides) = &vm.overrides {
                overrides.apply(&spec)?;
            }
            firemage_errors::ensure_valid!(
                vm.outputs.len() <= MANIFEST_MAX_OUTPUTS,
                "VM {name} declares more than {MANIFEST_MAX_OUTPUTS} outputs"
            );
            for output in &vm.outputs {
                ensure_guest_path(&output.path)?;
            }
        }
        for name in self.secret_references()? {
            firemage_errors::ensure_valid!(
                secrets.contains(name.as_str()),
                "secret {name:?} is referenced but not declared in [[secrets]]"
            );
        }
        Ok(())
    }
}
