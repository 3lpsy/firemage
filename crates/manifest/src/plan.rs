use crate::Resolved;
use firemage_wire::{ManifestAsset, ManifestDocument, ManifestKernel, ManifestVm};
use std::path::PathBuf;

/// A file-backed entry the client pushes before posting the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upload {
    Kernel {
        name: String,
        alias: String,
        path: PathBuf,
    },
    Asset {
        alias: String,
        filename: String,
        path: PathBuf,
    },
}

/// What an API apply needs: the document with file references rewritten to references,
/// and the uploads that make those references resolve.
#[derive(Debug, Clone)]
pub struct Plan {
    pub document: ManifestDocument,
    pub uploads: Vec<Upload>,
}

impl Resolved {
    /// The portable document: file-backed kernels and assets become references, secrets
    /// become names, VM documents carry their outputs and overrides. No filesystem access.
    pub fn document(&self) -> ManifestDocument {
        ManifestDocument {
            secret_sources: self
                .secrets
                .iter()
                .filter_map(|secret| {
                    secret
                        .source
                        .as_ref()
                        .map(|source| (secret.name.clone(), source.clone()))
                })
                .collect(),
            identities: self.identities.clone(),
            server_trust: self.server_trust.clone(),
            identity_bindings: self.identity_bindings.clone(),
            service_maps: self.service_maps.clone(),
            mounts: self.mounts.clone(),
            credential_providers: self.credential_providers.clone(),
            version: 1,
            kernels: self
                .kernels
                .iter()
                .map(|kernel| ManifestKernel {
                    connection: kernel.connection.clone(),
                    name: kernel.name.clone(),
                    alias: kernel.alias.clone(),
                    url: kernel.url.clone(),
                    sha256: kernel.sha256.clone(),
                })
                .collect(),
            assets: self
                .assets
                .iter()
                .map(|asset| ManifestAsset {
                    auth: asset.auth.clone(),
                    git: asset.git.clone(),
                    connection: asset.connection.clone(),
                    alias: asset.alias.clone(),
                    filename: (!asset.filename.is_empty()).then(|| asset.filename.clone()),
                    url: asset.url.clone(),
                    sha256: asset.sha256.clone(),
                })
                .collect(),
            secrets: self.secrets.iter().map(|s| s.name.clone()).collect(),
            networks: self.networks.clone(),
            upstream_proxies: self.upstream_proxies.clone(),
            egress: self.egress.clone(),
            vms: self
                .vms
                .iter()
                .map(|vm| ManifestVm {
                    config: vm.document.clone(),
                    outputs: vm.outputs.clone(),
                    overrides: vm.overrides.clone(),
                })
                .collect(),
        }
    }
    /// `document` as TOML, for `manifest validate --print`.
    pub fn document_toml(&self) -> anyhow::Result<String> {
        Ok(toml::to_string_pretty(&self.document())?)
    }
    /// The document plus every `file =` kernel and asset resolved to a host path.
    pub fn plan(&self) -> anyhow::Result<Plan> {
        let mut uploads = Vec::new();
        for kernel in &self.kernels {
            if let Some(file) = &kernel.file {
                uploads.push(Upload::Kernel {
                    name: kernel.name.clone(),
                    alias: kernel.alias.clone(),
                    path: file.resolve(&self.base)?,
                });
            }
        }
        for asset in &self.assets {
            if let Some(file) = &asset.file {
                uploads.push(Upload::Asset {
                    alias: asset.alias.clone(),
                    filename: asset.filename.clone(),
                    path: file.resolve(&self.base)?,
                });
            }
        }
        Ok(Plan {
            document: self.document(),
            uploads,
        })
    }
}
