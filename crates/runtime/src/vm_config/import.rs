use crate::Runtime;
use crate::VmEdit;
use firemage_errors::ExpectedContext;
use firemage_vm_log_layer::vm_span;
use firemage_wire::{Vm, VmConfigDocument, VmConfigImport, VmConfigPreview, VmSpec};
use tracing::Instrument;

/// How a portable document becomes a VM: `allow_local` admits `Asset::Local` disks
/// (manifests under `direct`), `keep_address` keeps the document's guest address for a new
/// VM instead of taking a suggestion, and `rebuild` rebuilds an existing VM's root disk when
/// the document names a different root image.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImportOptions {
    pub allow_local: bool,
    pub keep_address: bool,
    pub rebuild: bool,
}

/// Parses a portable VM document with the API size limit.
pub fn parse_vm_config(toml: &str) -> anyhow::Result<VmConfigDocument> {
    firemage_errors::ensure_valid!(toml.len() <= 1024 * 1024, "VM config import exceeds 1 MiB");
    firemage_redact::from_toml(toml)
        .expected(firemage_errors::Kind::Invalid, "invalid portable VM config")
}

impl Runtime {
    /// API import: parse, apply the optional name, resolve with default options.
    pub async fn resolve_vm_config(
        &self,
        owner: &str,
        input: &VmConfigImport,
        existing: Option<&str>,
    ) -> anyhow::Result<(VmSpec, VmConfigPreview)> {
        let mut doc = parse_vm_config(&input.toml)?;
        if let Some(name) = &input.name {
            doc.vm.name.clone_from(name);
        }
        self.resolve_vm_document(owner, doc, existing, ImportOptions::default())
            .await
    }
    /// Defines a new VM or replaces `existing` from a portable document.
    pub async fn import_vm_document(
        &self,
        owner: &str,
        mut doc: VmConfigDocument,
        name: Option<String>,
        existing: Option<&str>,
        options: ImportOptions,
    ) -> anyhow::Result<Vm> {
        if let Some(name) = name {
            doc.vm.name = name;
        }
        let (spec, _) = self
            .resolve_vm_document(owner, doc, existing, options)
            .await?;
        match existing {
            Some(id) => {
                async {
                    tracing::info!("vm config document imported");
                    self.rebuild_for_document(owner, id, &spec, options, None)
                        .await?;
                    self.update(owner, id, spec).await
                }
                .instrument(vm_span!(id, Config))
                .await
            }
            None => self.define(owner, spec).await,
        }
    }
    /// Replaces `existing` from a portable document only where its normalized spec differs.
    pub async fn converge_vm_document(
        &self,
        owner: &str,
        doc: VmConfigDocument,
        existing: &str,
        options: ImportOptions,
    ) -> anyhow::Result<VmEdit> {
        let (spec, _) = self
            .resolve_vm_document(owner, doc, Some(existing), options)
            .await?;
        async {
            tracing::debug!("vm config document converging");
            self.rebuild_for_document(owner, existing, &spec, options, None)
                .await?;
            self.converge(owner, existing, spec).await
        }
        .instrument(vm_span!(existing, Config))
        .await
    }
    pub async fn import_vm_config(
        &self,
        owner: &str,
        input: &VmConfigImport,
        existing: Option<&str>,
    ) -> anyhow::Result<Vm> {
        self.import_vm_config_if_match(owner, input, existing, None)
            .await
    }
    pub async fn import_vm_config_if_match(
        &self,
        owner: &str,
        input: &VmConfigImport,
        existing: Option<&str>,
        revision: Option<&str>,
    ) -> anyhow::Result<Vm> {
        let mut doc = parse_vm_config(&input.toml)?;
        if let Some(name) = &input.name {
            doc.vm.name.clone_from(name);
        }
        let (spec, _) = self
            .resolve_vm_document(
                owner,
                doc,
                existing,
                ImportOptions {
                    keep_address: input.keep_address,
                    ..ImportOptions::default()
                },
            )
            .await?;
        match existing {
            Some(id) => {
                let options = ImportOptions {
                    rebuild: input.rebuild,
                    ..ImportOptions::default()
                };
                async {
                    tracing::info!(rebuild = input.rebuild, "vm config imported");
                    // A rebuild checks the caller's revision and moves it, so the edit that
                    // follows applies to the rebuilt VM.
                    let rebuilt = self
                        .rebuild_for_document(owner, id, &spec, options, revision)
                        .await?;
                    let revision = if rebuilt { None } else { revision };
                    self.update_if_match(owner, id, spec, revision).await
                }
                .instrument(vm_span!(id, Config))
                .await
            }
            None => self.define(owner, spec).await,
        }
    }
}
