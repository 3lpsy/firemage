use crate::{Entry, Manifest};
use firemage_errors::ExpectedContext;

/// Which `[[section]]` a `manifest add|remove` verb targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Mounts,
    ServiceMaps,
    CredentialProviders,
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
            "service_maps" | "service-map" | "service-maps" => Self::ServiceMaps,
            "mounts" | "mount" => Self::Mounts,
            "credential_providers" | "credential-provider" => Self::CredentialProviders,
            "kernels" | "kernel" => Self::Kernels,
            "assets" | "asset" => Self::Assets,
            "networks" | "network" => Self::Networks,
            "upstream_proxies" | "upstream-proxy" | "upstream-proxies" => Self::UpstreamProxies,
            "egress" => Self::Egress,
            "secrets" | "secret" => Self::Secrets,
            "vms" | "vm" => Self::Vms,
            _ => {
                return Err(firemage_errors::invalid!(
                    "unknown manifest section {value:?}"
                ));
            }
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
    firemage_errors::ensure_valid!(
        items.len() < before,
        "no {what} named {key:?} in the manifest"
    );
    Ok(())
}
fn remove_entry<T>(
    items: &mut Vec<Entry<T>>,
    what: &str,
    key: &str,
    name: impl Fn(&T) -> &str,
) -> anyhow::Result<()> {
    remove_by(items, what, key, |item| entry_key(item, &name) == key)
}
/// Appends an inline entry or file reference whose key (name, alias or path) is new.
fn push_entry<T>(
    items: &mut Vec<Entry<T>>,
    entry: Entry<T>,
    what: &str,
    name: impl Fn(&T) -> &str,
) -> anyhow::Result<()> {
    let key = entry_key(&entry, &name).to_owned();
    firemage_errors::ensure_valid!(
        !items.iter().any(|item| entry_key(item, &name) == key),
        "{what} {key:?} is already in the manifest"
    );
    items.push(entry);
    Ok(())
}

impl Manifest {
    pub fn to_toml(&self) -> anyhow::Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }
    /// Removes the entry whose name, alias or referenced file equals `key`.
    pub fn remove(&mut self, section: Section, key: &str) -> anyhow::Result<()> {
        match section {
            Section::ServiceMaps => {
                remove_entry(&mut self.service_maps, "service map", key, |m| &m.alias)
            }
            Section::Mounts => remove_entry(&mut self.mounts, "mount", key, |m| &m.name),
            Section::CredentialProviders => remove_entry(
                &mut self.credential_providers,
                "credential provider",
                key,
                |p| &p.name,
            ),
            Section::Kernels => remove_by(&mut self.kernels, "kernel", key, |k| {
                k.name == key || k.alias == key
            }),
            Section::Assets => remove_by(&mut self.assets, "asset", key, |a| a.alias == key),
            Section::Networks => remove_entry(&mut self.networks, "network", key, |n| &n.name),
            Section::UpstreamProxies => {
                remove_entry(&mut self.upstream_proxies, "upstream proxy", key, |p| {
                    &p.alias
                })
            }
            Section::Egress => remove_entry(&mut self.egress, "egress policy", key, |e| &e.alias),
            Section::Secrets => remove_entry(&mut self.secrets, "secret", key, |s| &s.name),
            Section::Vms => remove_by(&mut self.vms, "VM", key, |vm| vm.key() == Some(key)),
        }
    }
    /// Adds an entry after checking that its key is not already present.
    pub fn add_kernel(&mut self, entry: crate::KernelEntry) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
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
        firemage_errors::ensure_valid!(
            !self.assets.iter().any(|a| a.alias == entry.alias),
            "asset {:?} is already in the manifest",
            entry.alias
        );
        self.assets.push(entry);
        Ok(())
    }
    /// A declaration, or a secrets file by path; either key must be new.
    pub fn add_secret(&mut self, entry: Entry<crate::SecretEntry>) -> anyhow::Result<()> {
        push_entry(&mut self.secrets, entry, "secret", |s| &s.name)
    }
    pub fn add_network(&mut self, entry: Entry<firemage_wire::NetworkSpec>) -> anyhow::Result<()> {
        push_entry(&mut self.networks, entry, "network", |n| &n.name)
    }
    pub fn add_upstream_proxy(
        &mut self,
        entry: Entry<firemage_wire::UpstreamProxyInput>,
    ) -> anyhow::Result<()> {
        push_entry(&mut self.upstream_proxies, entry, "upstream proxy", |p| {
            &p.alias
        })
    }
    pub fn add_egress(&mut self, entry: Entry<crate::PolicySource>) -> anyhow::Result<()> {
        push_entry(&mut self.egress, entry, "egress policy", |e| &e.alias)
    }
    pub fn add_mount(
        &mut self,
        entry: Entry<firemage_wire::MountDefinition>,
    ) -> anyhow::Result<()> {
        push_entry(&mut self.mounts, entry, "mount", |m| &m.name)
    }
    pub fn add_credential_provider(
        &mut self,
        entry: Entry<firemage_wire::CredentialProviderInput>,
    ) -> anyhow::Result<()> {
        push_entry(
            &mut self.credential_providers,
            entry,
            "credential provider",
            |p| &p.name,
        )
    }
    pub fn add_service_map(
        &mut self,
        entry: Entry<firemage_wire::ServiceMapDefinition>,
    ) -> anyhow::Result<()> {
        push_entry(&mut self.service_maps, entry, "service map", |m| &m.alias)
    }
    /// A VM keyed by its file, or by `config.vm.name` for inline and `base` entries.
    pub fn add_vm(&mut self, entry: crate::VmEntry) -> anyhow::Result<()> {
        entry.ensure_shape(self.vms.len() + 1)?;
        let key = entry.key().context_invalid("VM entry has no key")?;
        firemage_errors::ensure_valid!(
            !self.vms.iter().any(|vm| vm.key() == Some(key)),
            "VM {key:?} is already in the manifest"
        );
        self.vms.push(entry);
        Ok(())
    }
}
