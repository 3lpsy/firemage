//! Declared guest outputs copied to the host after a VM stops; shared by direct runs and
//! `manifest apply`.
use crate::backend::Backend;
use firemage_manifest::Output;
use firemage_wire::{Run, Vm, ensure_guest_path, ensure_name};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// `<base>/<vm>/[<run-number>/]`; the VM name is validated so it cannot leave `base`.
pub fn directory(base: &Path, vm_name: &str, run: Option<u32>) -> anyhow::Result<PathBuf> {
    ensure_name(vm_name)?;
    let mut dir = base.join(vm_name);
    if let Some(number) = run {
        dir = dir.join(number.to_string());
    }
    Ok(dir)
}

/// Creates the missing directories of `path`, each 0700 as it appears; existing ones keep
/// their mode.
fn create_private(path: &Path) -> std::io::Result<()> {
    let mut missing = Vec::new();
    let mut current = path;
    while !current.exists() {
        missing.push(current);
        current = match current.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => break,
        };
    }
    for dir in missing.into_iter().rev() {
        std::fs::create_dir(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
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
    create_private(&dir)?;
    let run_id = run.map(|run| run.id.as_str());
    for output in outputs {
        ensure_guest_path(&output.path)?;
        match crate::guest::read_file(backend, &vm.id, &output.path, run_id).await? {
            Some(bytes) => {
                let target = dir.join(&output.path);
                if let Some(parent) = target.parent() {
                    create_private(parent)?;
                }
                std::fs::write(&target, bytes)?;
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))?;
            }
            None if output.optional => {}
            None => anyhow::bail!("{} was not produced by the guest", output.path),
        }
    }
    eprintln!("outputs: {}", dir.display());
    Ok(Some(dir))
}

#[cfg(test)]
mod tests {
    use super::{create_private, directory};
    use std::{os::unix::fs::PermissionsExt, path::Path};

    #[test]
    fn created_directories_are_private_and_existing_ones_keep_their_mode() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("out");
        std::fs::create_dir(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private(&base.join("build").join("3")).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&base), 0o755);
        assert_eq!(mode(&base.join("build")), 0o700);
        assert_eq!(mode(&base.join("build").join("3")), 0o700);
    }

    #[test]
    fn layout_nests_run_numbers_and_refuses_names_that_leave_the_base() {
        let base = Path::new("out");
        assert_eq!(
            directory(base, "build", Some(3)).unwrap(),
            Path::new("out/build/3")
        );
        assert_eq!(
            directory(base, "shell", None).unwrap(),
            Path::new("out/shell")
        );
        for bad in ["..", "../x", "a/b", "", "/abs"] {
            assert!(directory(base, bad, None).is_err(), "{bad}");
        }
    }
}
