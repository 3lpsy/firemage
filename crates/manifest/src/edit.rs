use crate::{Entry, Manifest};
use anyhow::Context;

/// Which `[[section]]` a `manifest add|remove` verb targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Kernels,
    Assets,
    Networks,
    UpstreamProxies,
    Egress,
    Secrets,
    Vms,
}
impl std::str::FromStr for Section {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> anyhow::Result<Self> {
        Ok(match value {
            "kernels" | "kernel" => Self::Kernels,
            "assets" | "asset" => Self::Assets,
            "networks" | "network" => Self::Networks,
            "upstream_proxies" | "upstream-proxy" | "upstream-proxies" => Self::UpstreamProxies,
            "egress" => Self::Egress,
            "secrets" | "secret" => Self::Secrets,
            "vms" | "vm" => Self::Vms,
            _ => anyhow::bail!("unknown manifest section {value:?}"),
        })
    }
}

fn entry_key<T>(entry: &Entry<T>, name: impl Fn(&T) -> &str) -> &str {
    match entry {
        Entry::File { file } => file.as_str(),
        Entry::Inline(value) => name(value),
    }
}
fn remove_by<T>(
    items: &mut Vec<T>,
    what: &str,
    key: &str,
    matches: impl Fn(&T) -> bool,
) -> anyhow::Result<()> {
    let before = items.len();
    items.retain(|item| !matches(item));
    anyhow::ensure!(
        items.len() < before,
        "no {what} named {key:?} in the manifest"
    );
    Ok(())
}

impl Manifest {
    pub fn to_toml(&self) -> anyhow::Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }
    /// Removes the entry whose name, alias or referenced file equals `key`.
    pub fn remove(&mut self, section: Section, key: &str) -> anyhow::Result<()> {
        match section {
            Section::Kernels => remove_by(&mut self.kernels, "kernel", key, |k| {
                k.name == key || k.alias == key
            }),
            Section::Assets => remove_by(&mut self.assets, "asset", key, |a| a.alias == key),
            Section::Networks => remove_by(&mut self.networks, "network", key, |n| {
                entry_key(n, |n| &n.name) == key
            }),
            Section::UpstreamProxies => {
                remove_by(&mut self.upstream_proxies, "upstream proxy", key, |p| {
                    entry_key(p, |p| &p.alias) == key
                })
            }
            Section::Egress => remove_by(&mut self.egress, "egress policy", key, |e| {
                entry_key(e, |e| &e.alias) == key
            }),
            Section::Secrets => remove_by(&mut self.secrets, "secret", key, |s| s.name == key),
            Section::Vms => remove_by(&mut self.vms, "VM", key, |vm| {
                vm.file.as_ref().is_some_and(|f| f.as_str() == key)
                    || vm.config.as_ref().is_some_and(|c| c.vm.name == key)
            }),
        }
    }
    /// Adds an entry after checking that its key is not already present.
    pub fn add_kernel(&mut self, entry: crate::KernelEntry) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self
                .kernels
                .iter()
                .any(|k| k.name == entry.name || k.alias == entry.alias),
            "kernel {:?} is already in the manifest",
            entry.name
        );
        self.kernels.push(entry);
        Ok(())
    }
    pub fn add_asset(&mut self, entry: crate::AssetEntry) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.assets.iter().any(|a| a.alias == entry.alias),
            "asset {:?} is already in the manifest",
            entry.alias
        );
        self.assets.push(entry);
        Ok(())
    }
    pub fn add_secret(&mut self, entry: crate::SecretEntry) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.secrets.iter().any(|s| s.name == entry.name),
            "secret {:?} is already in the manifest",
            entry.name
        );
        self.secrets.push(entry);
        Ok(())
    }
    pub fn add_network(&mut self, entry: Entry<firemage_wire::NetworkSpec>) -> anyhow::Result<()> {
        let key = entry_key(&entry, |n| &n.name).to_owned();
        anyhow::ensure!(
            !self
                .networks
                .iter()
                .any(|n| entry_key(n, |n| &n.name) == key),
            "network {key:?} is already in the manifest"
        );
        self.networks.push(entry);
        Ok(())
    }
    pub fn add_upstream_proxy(
        &mut self,
        entry: Entry<firemage_wire::UpstreamProxyInput>,
    ) -> anyhow::Result<()> {
        let key = entry_key(&entry, |p| &p.alias).to_owned();
        anyhow::ensure!(
            !self
                .upstream_proxies
                .iter()
                .any(|p| entry_key(p, |p| &p.alias) == key),
            "upstream proxy {key:?} is already in the manifest"
        );
        self.upstream_proxies.push(entry);
        Ok(())
    }
    pub fn add_egress(&mut self, entry: Entry<crate::PolicyEntry>) -> anyhow::Result<()> {
        let key = entry_key(&entry, |e| &e.alias).to_owned();
        anyhow::ensure!(
            !self
                .egress
                .iter()
                .any(|e| entry_key(e, |e| &e.alias) == key),
            "egress policy {key:?} is already in the manifest"
        );
        self.egress.push(entry);
        Ok(())
    }
    pub fn add_vm(&mut self, entry: crate::VmEntry) -> anyhow::Result<()> {
        anyhow::ensure!(
            entry.file.is_some() != entry.config.is_some(),
            "a VM entry needs exactly one of file or config"
        );
        let key = entry
            .file
            .as_ref()
            .map(|f| f.as_str().to_owned())
            .or_else(|| entry.config.as_ref().map(|c| c.vm.name.clone()))
            .context("VM entry has no key")?;
        anyhow::ensure!(
            !self
                .vms
                .iter()
                .any(|vm| vm.file.as_ref().is_some_and(|f| f.as_str() == key)
                    || vm.config.as_ref().is_some_and(|c| c.vm.name == key)),
            "VM {key:?} is already in the manifest"
        );
        self.vms.push(entry);
        Ok(())
    }
}
