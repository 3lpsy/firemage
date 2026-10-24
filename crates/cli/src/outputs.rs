//! Declared guest outputs copied to the host after a VM stops; shared by direct runs and
//! `manifest apply`.
use crate::backend::Backend;
use firemage_manifest::Output;
use firemage_wire::{Run, Vm, ensure_guest_path, ensure_name};
use std::path::{Path, PathBuf};

mod files;
use files::OutputDirectory;

/// `<base>/<vm>/[<run-number>/]`; the VM name is validated so it cannot leave `base`.
pub fn directory(base: &Path, vm_name: &str, run: Option<u32>) -> anyhow::Result<PathBuf> {
    ensure_name(vm_name)?;
    let mut dir = base.join(vm_name);
    if let Some(number) = run {
        dir = dir.join(number.to_string());
    }
    Ok(dir)
}

/// Copies declared guest files under `directory(base, ..)` through the type-checked inode
/// walk (every created directory 0700, files 0600). A missing file fails unless the output
/// is optional.
pub async fn collect(
    backend: &Backend,
    vm: &Vm,
    run: Option<&Run>,
    outputs: &[Output],
    base: &Path,
) -> anyhow::Result<Option<PathBuf>> {
    if outputs.is_empty() {
        return Ok(None);
    }
    let dir = directory(base, &vm.spec.name, run.map(|run| run.number))?;
    let destination = OutputDirectory::open(base, &vm.spec.name, run.map(|run| run.number))?;
    let run_id = run.map(|run| run.id.as_str());
    for output in outputs {
        ensure_guest_path(&output.path)?;
        match crate::guest::read_file(backend, &vm.id, &output.path, run_id).await? {
            Some(bytes) => {
                destination.write(&output.path, &bytes)?;
            }
            None if output.optional => {}
            None => anyhow::bail!("{} was not produced by the guest", output.path),
        }
    }
    eprintln!("outputs: {}", dir.display());
    Ok(Some(dir))
}

#[cfg(test)]
#[path = "outputs/tests.rs"]
mod tests;
