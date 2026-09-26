use crate::backend::Backend;
use firemage_manifest::Output;
use firemage_wire::{Run, Vm, ensure_guest_path};
use std::{os::unix::fs::PermissionsExt, path::PathBuf};

/// Copies declared guest files to `<data-dir>/outputs/<vm>/[<run-number>/]<path>` through
/// the type-checked inode walk. A missing file fails unless the output is optional.
pub async fn collect(
    backend: &Backend,
    vm: &Vm,
    run: Option<&Run>,
    outputs: &[Output],
) -> anyhow::Result<Option<PathBuf>> {
    if outputs.is_empty() {
        return Ok(None);
    }
    let direct = backend.direct().expect("direct backend");
    let mut base = direct
        .engine
        .config()
        .data_dir()
        .join("outputs")
        .join(&vm.spec.name);
    if let Some(run) = run {
        base = base.join(run.number.to_string());
    }
    std::fs::create_dir_all(&base)?;
    std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700))?;
    let run_id = run.map(|run| run.id.as_str());
    for output in outputs {
        ensure_guest_path(&output.path)?;
        match crate::guest::read_file(backend, &vm.id, &output.path, run_id).await? {
            Some(bytes) => {
                let target = base.join(&output.path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&target, bytes)?;
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))?;
            }
            None if output.optional => {}
            None => anyhow::bail!("{} was not produced by the guest", output.path),
        }
    }
    eprintln!("outputs: {}", base.display());
    Ok(Some(base))
}
