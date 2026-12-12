use crate::read::{DOCUMENT_MAX_BYTES, read_toml};
use crate::{Output, RelPath, VmConfig, VmEntry};
use firemage_errors::ExpectedContext;
use firemage_wire::{Asset, RunOverrides, VmConfigDocument};
use serde::Deserialize;
use std::path::Path;

/// One VM with its document loaded and relative local disk paths absolutized.
#[derive(Debug, Clone)]
pub struct ResolvedVm {
    pub document: VmConfigDocument,
    pub outputs: Vec<Output>,
    pub overrides: Option<RunOverrides>,
}

/// Entry `number` (1-based) read against the manifest directory `base`.
pub(crate) fn resolve(base: &Path, number: usize, vm: &VmEntry) -> anyhow::Result<ResolvedVm> {
    vm.ensure_shape(number)?;
    let mut document = match (&vm.file, &vm.base, &vm.config) {
        (Some(file), _, _) => read_toml(base, file)?,
        (None, Some(file), config) => {
            let name = config.as_ref().and_then(VmConfig::name).unwrap_or_default();
            merged(base, file, config.as_ref(), vm.append.as_ref())
                .context_invalid(format!("VM {name} (base {})", file.as_str()))?
        }
        (None, None, Some(config)) => config.document()?,
        (None, None, None) => {
            return Err(firemage_errors::invalid!(
                "VM entry {number} has no document"
            ));
        }
    };
    absolutize_local(base, &mut document)?;
    let mut overrides = vm.overrides.clone();
    if let Some(file) = &vm.userdata_file {
        firemage_errors::ensure_valid!(
            overrides.as_ref().is_none_or(|o| o.userdata.is_none()),
            "a VM entry names userdata_file or overrides.userdata, not both"
        );
        let text = crate::read::read_text(&file.resolve(base)?, DOCUMENT_MAX_BYTES)
            .context_invalid(file.as_str().to_owned())?;
        overrides.get_or_insert_default().userdata = Some(crate::interpolate(&text)?);
    }
    Ok(ResolvedVm {
        document,
        outputs: vm.outputs.clone(),
        overrides,
    })
}

/// The interpolated base, `config` merged over it, then `append` concatenated.
fn merged(
    base: &Path,
    file: &RelPath,
    config: Option<&VmConfig>,
    append: Option<&toml::Table>,
) -> anyhow::Result<VmConfigDocument> {
    let mut table: toml::Table = read_toml(base, file)?;
    normalize_policies(&mut table)?;
    if let Some(config) = config {
        let mut overlay = config.table()?;
        normalize_policies(&mut overlay)?;
        super::merge::merge(&mut table, overlay);
    }
    if let Some(append) = append {
        super::merge::append(&mut table, append, "append")?;
    }
    Ok(VmConfigDocument::deserialize(toml::Value::Table(table))?)
}

/// Relative `Asset::Local` paths are manifest-relative; absolute ones pass through so an
/// export round-trips. The runtime still enforces `local_asset_roots` on both.
fn absolutize_local(base: &Path, document: &mut VmConfigDocument) -> anyhow::Result<()> {
    let vm = &mut document.vm;
    for asset in vm
        .rootfs
        .iter_mut()
        .chain(vm.initrd.iter_mut())
        .chain(vm.drives.iter_mut().map(|drive| &mut drive.asset))
    {
        if let Asset::Local { path } = asset
            && path.is_relative()
        {
            let relative = RelPath::new(path.to_string_lossy().into_owned())?;
            *path = base.join(relative.as_str());
        }
    }
    Ok(())
}

fn normalize_policies(table: &mut toml::Table) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        !(table.contains_key("egress_policy_alias") && table.contains_key("egress_policy_aliases")),
        "choose egress_policy_aliases or legacy egress_policy_alias, not both"
    );
    if let Some(legacy) = table.remove("egress_policy_alias") {
        firemage_errors::ensure_valid!(
            legacy.is_str(),
            "legacy egress policy alias must be a string"
        );
        table.insert(
            "egress_policy_aliases".into(),
            toml::Value::Array(vec![legacy]),
        );
    }
    Ok(())
}
