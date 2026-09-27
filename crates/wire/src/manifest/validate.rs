use super::ManifestDocument;
use crate::{
    FileAssetUpload, VmKind, ensure_asset_alias, ensure_guest_path, ensure_kernel_name, ensure_name,
};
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
        anyhow::ensure!(set.insert(value), "duplicate {kind} {value:?}");
    }
    Ok(set)
}
fn ensure_entries(section: &str, count: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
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
        let parsed = url::Url::parse(url).map_err(|_| anyhow::anyhow!("{what}: invalid url"))?;
        anyhow::ensure!(parsed.scheme() == "https", "{what}: url must use https");
        anyhow::ensure!(sha256.is_some(), "{what}: url needs a sha256");
    }
    if let Some(hash) = sha256 {
        anyhow::ensure!(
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
        anyhow::ensure!(
            self.version == 1,
            "unsupported manifest version {}; expected version = 1",
            self.version
        );
        for (section, count) in [
            ("kernels", self.kernels.len()),
            ("assets", self.assets.len()),
            ("secrets", self.secrets.len()),
            ("networks", self.networks.len()),
            ("upstream_proxies", self.upstream_proxies.len()),
            ("egress", self.egress.len()),
            ("vms", self.vms.len()),
        ] {
            ensure_entries(section, count)?;
        }
        for kernel in &self.kernels {
            ensure_kernel_name(&kernel.name)?;
            ensure_asset_alias(&kernel.alias)?;
            ensure_import_source(
                &format!("kernel {}", kernel.name),
                kernel.url.as_deref(),
                kernel.sha256.as_deref(),
            )?;
        }
        for asset in &self.assets {
            match &asset.filename {
                Some(filename) => FileAssetUpload {
                    alias: asset.alias.clone(),
                    filename: filename.clone(),
                }
                .validate()?,
                None => {
                    ensure_asset_alias(&asset.alias)?;
                    anyhow::ensure!(
                        asset.url.is_none(),
                        "asset {}: url needs a filename",
                        asset.alias
                    );
                }
            }
            ensure_import_source(
                &format!("asset {}", asset.alias),
                asset.url.as_deref(),
                asset.sha256.as_deref(),
            )?;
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
            policy.policy.validate()?;
            anyhow::ensure!(
                policy.policy.upstream.is_none(),
                "egress {}: select an upstream proxy by alias, not inline",
                policy.alias
            );
            if let Some(alias) = &policy.upstream_proxy {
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
        for vm in &self.vms {
            let doc = &vm.config;
            let name = &doc.vm.name;
            anyhow::ensure!(
                serde_json::to_vec(doc)?.len() <= VM_MAX_BYTES,
                "VM {name} exceeds 1 MiB"
            );
            doc.ensure_portable(allow_local)?;
            doc.vm.validate()?;
            if let Some(alias) = &doc.kernel_alias {
                anyhow::ensure!(
                    kernel_aliases.contains(alias.as_str()),
                    "VM {name} references unknown kernel alias {alias:?}"
                );
            }
            for attachment in &doc.attachments {
                anyhow::ensure!(
                    asset_aliases.contains(attachment.alias.as_str()),
                    "VM {name} references unknown asset alias {:?}",
                    attachment.alias
                );
            }
            if let Some(net) = &doc.vm.network {
                anyhow::ensure!(
                    networks.contains(net.network.as_str()),
                    "VM {name} references unknown network {:?}",
                    net.network
                );
            }
            if let Some(alias) = &doc.egress_policy_alias {
                anyhow::ensure!(
                    policies.contains(alias.as_str()),
                    "VM {name} references unknown egress policy {alias:?}"
                );
            }
            anyhow::ensure!(
                vm.overrides.is_none() || doc.vm.kind() == VmKind::Job,
                "VM {name}: run overrides require kind = \"job\""
            );
            if let Some(overrides) = &vm.overrides {
                overrides.apply(&doc.vm)?;
            }
            anyhow::ensure!(
                vm.outputs.len() <= MANIFEST_MAX_OUTPUTS,
                "VM {name} declares more than {MANIFEST_MAX_OUTPUTS} outputs"
            );
            for output in &vm.outputs {
                ensure_guest_path(&output.path)?;
            }
        }
        for name in self.secret_references()? {
            anyhow::ensure!(
                secrets.contains(name.as_str()),
                "secret {name:?} is referenced but not declared in [[secrets]]"
            );
        }
        Ok(())
    }
}
