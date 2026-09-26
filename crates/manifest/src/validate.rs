use crate::{Resolved, ensure_env_name};
use firemage_wire::{
    FileAssetUpload, VmKind, ensure_asset_alias, ensure_guest_path, ensure_kernel_name, ensure_name,
};
use std::collections::BTreeSet;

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
fn ensure_one_source(
    what: &str,
    file: bool,
    url: Option<&str>,
    sha256: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        file != url.is_some(),
        "{what} needs exactly one of file or url"
    );
    if let Some(url) = url {
        let parsed = url::Url::parse(url).map_err(|_| anyhow::anyhow!("{what}: invalid url"))?;
        anyhow::ensure!(parsed.scheme() == "https", "{what}: url must use https");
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
fn secret_references(value: &serde_json::Value, names: &mut BTreeSet<String>) {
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

impl Resolved {
    /// Offline checks: shapes, uniqueness and cross references. Returns warnings (referenced
    /// environment variables that are unset right now); errors are hard failures.
    pub fn validate(&self) -> anyhow::Result<Vec<String>> {
        for kernel in &self.kernels {
            ensure_kernel_name(&kernel.name)?;
            ensure_asset_alias(&kernel.alias)?;
            ensure_one_source(
                &format!("kernel {}", kernel.name),
                kernel.file.is_some(),
                kernel.url.as_deref(),
                kernel.sha256.as_deref(),
            )?;
        }
        for asset in &self.assets {
            FileAssetUpload {
                alias: asset.alias.clone(),
                filename: asset.filename.clone(),
            }
            .validate()?;
            ensure_one_source(
                &format!("asset {}", asset.alias),
                asset.file.is_some(),
                asset.url.as_deref(),
                asset.sha256.as_deref(),
            )?;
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
        for secret in &self.secrets {
            ensure_name(&secret.name)?;
            ensure_env_name(&secret.env)?;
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
        let proxies = unique(
            "upstream proxy alias",
            self.upstream_proxies.iter().map(|p| p.alias.as_str()),
        )?;
        let policies = unique("egress alias", self.egress.iter().map(|p| p.alias.as_str()))?;
        let secrets = unique("secret name", self.secrets.iter().map(|s| s.name.as_str()))?;
        unique(
            "VM name",
            self.vms.iter().map(|vm| vm.document.vm.name.as_str()),
        )?;
        let mut referenced = BTreeSet::new();
        for policy in &self.egress {
            if let Some(alias) = &policy.upstream_proxy {
                anyhow::ensure!(
                    proxies.contains(alias.as_str()),
                    "egress {} references unknown upstream proxy {alias:?}",
                    policy.alias
                );
            }
            secret_references(&serde_json::to_value(&policy.policy)?, &mut referenced);
        }
        for proxy in &self.upstream_proxies {
            secret_references(&serde_json::to_value(proxy)?, &mut referenced);
        }
        for vm in &self.vms {
            let doc = &vm.document;
            let name = &doc.vm.name;
            doc.ensure_portable(true)?;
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
            for output in &vm.outputs {
                ensure_guest_path(&output.path)?;
            }
            secret_references(&serde_json::to_value(&doc.vm)?, &mut referenced);
        }
        for name in &referenced {
            anyhow::ensure!(
                secrets.contains(name.as_str()),
                "secret {name:?} is referenced but not declared in [[secrets]]"
            );
        }
        Ok(self
            .secrets
            .iter()
            .filter(|secret| std::env::var_os(&secret.env).is_none())
            .map(|secret| {
                format!(
                    "secret {} reads unset environment variable {}",
                    secret.name, secret.env
                )
            })
            .collect())
    }
}
