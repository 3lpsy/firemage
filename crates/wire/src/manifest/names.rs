use crate::{ALIAS_RULE, ManifestDocument, is_alias};
use std::collections::{BTreeMap, BTreeSet};

/// What an owner's library already holds, keyed the way manifest apply matches each section.
#[derive(Debug, Default)]
pub struct LibraryNames {
    pub secrets: BTreeSet<String>,
    /// Kernel name to its alias; kernels are matched by name.
    pub kernels: BTreeMap<String, Option<String>>,
    pub assets: BTreeSet<String>,
    pub networks: BTreeSet<String>,
    pub upstream_proxies: BTreeSet<String>,
    pub egress: BTreeSet<String>,
    pub credential_providers: BTreeSet<String>,
    pub mounts: BTreeSet<String>,
    /// Service map alias to its route names.
    pub service_maps: BTreeMap<String, BTreeSet<String>>,
    pub vms: BTreeSet<String>,
}

impl ManifestDocument {
    /// Refuses the document when `new_legacy_names` finds any, listing every one.
    pub fn ensure_new_names(&self, library: &LibraryNames) -> anyhow::Result<()> {
        let names = self.new_legacy_names(library);
        firemage_errors::ensure_valid!(
            names.is_empty(),
            "new names {ALIAS_RULE}, and not look like an ID; rename {}",
            names.join(", ")
        );
        Ok(())
    }

    /// Every name this document would create or rename in `library` that breaks the 0.23
    /// alias rule, as `kind "name"`. Names `library` already holds keep working as stored.
    pub fn new_legacy_names(&self, library: &LibraryNames) -> Vec<String> {
        let mut found = Vec::new();
        let mut check = |kind: &str, name: &str, is_held: bool| {
            if !is_held && !is_alias(name) {
                found.push(format!("{kind} {name:?}"));
            }
        };
        for name in &self.secrets {
            check("secret", name, library.secrets.contains(name));
        }
        for kernel in &self.kernels {
            let stored = library.kernels.get(&kernel.name).and_then(Option::as_deref);
            check(
                "kernel alias",
                &kernel.alias,
                stored == Some(kernel.alias.as_str()),
            );
        }
        for asset in &self.assets {
            check("asset", &asset.alias, library.assets.contains(&asset.alias));
        }
        for network in &self.networks {
            check(
                "network",
                &network.name,
                library.networks.contains(&network.name),
            );
        }
        for proxy in &self.upstream_proxies {
            let is_held = library.upstream_proxies.contains(&proxy.alias);
            check("upstream proxy", &proxy.alias, is_held);
        }
        for policy in &self.egress {
            check(
                "egress policy",
                &policy.alias,
                library.egress.contains(&policy.alias),
            );
        }
        for provider in &self.credential_providers {
            let is_held = library.credential_providers.contains(&provider.name);
            check("credential provider", &provider.name, is_held);
        }
        for mount in &self.mounts {
            check("mount", &mount.name, library.mounts.contains(&mount.name));
        }
        for map in &self.service_maps {
            let routes = library.service_maps.get(&map.alias);
            check("service map", &map.alias, routes.is_some());
            for route in &map.routes {
                let is_held = routes.is_some_and(|names| names.contains(&route.name));
                check("service route", &route.name, is_held);
            }
        }
        for vm in &self.vms {
            let name = &vm.config.vm.name;
            check("VM", name, library.vms.contains(name));
        }
        found
    }
}
