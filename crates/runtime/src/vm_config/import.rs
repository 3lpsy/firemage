use crate::Runtime;
use crate::VmEdit;
use anyhow::Context;
use firemage_wire::{Vm, VmConfigDocument, VmConfigImport, VmConfigPreview, VmSpec};

/// How a portable document becomes a VM: `allow_local` admits `Asset::Local` disks
/// (manifests under `direct`), `keep_address` keeps the document's guest address for a new
/// VM instead of taking a suggestion.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImportOptions {
    pub allow_local: bool,
    pub keep_address: bool,
}

/// Parses a portable VM document with the API size limit.
pub fn parse_vm_config(toml: &str) -> anyhow::Result<VmConfigDocument> {
    anyhow::ensure!(toml.len() <= 1024 * 1024, "VM config import exceeds 1 MiB");
    firemage_redact::from_toml(toml).context("invalid portable VM config")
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
            Some(id) => self.update(owner, id, spec).await,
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
        self.converge(owner, existing, spec).await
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
            Some(id) => self.update_if_match(owner, id, spec, revision).await,
            None => self.define(owner, spec).await,
        }
    }
}
