use anyhow::Context;
use std::{
    collections::BTreeSet,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub(super) fn executable(candidates: &[&str]) -> anyhow::Result<PathBuf> {
    let path = candidates
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .context("isolated extraction requires host-installed bubblewrap, debugfs and ldd")?;
    trusted_path(path)
}

fn trusted_path(path: &Path) -> anyhow::Result<PathBuf> {
    let resolved = std::fs::canonicalize(path)?;
    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor)?;
        anyhow::ensure!(
            metadata.uid() == 0 && (metadata.is_symlink() || metadata.mode() & 0o022 == 0),
            "extraction dependency paths must not be replaceable by unprivileged users"
        );
    }
    for ancestor in resolved.ancestors() {
        let metadata = std::fs::metadata(ancestor)?;
        anyhow::ensure!(
            metadata.uid() == 0 && metadata.mode() & 0o022 == 0,
            "extraction executable and library paths must be root-owned and not writable by other users"
        );
    }
    anyhow::ensure!(
        resolved.is_file(),
        "extraction dependency must be a regular file"
    );
    Ok(resolved)
}

pub(super) async fn dependencies(binary: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let ldd = executable(&["/usr/bin/ldd", "/bin/ldd"])?;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        Command::new(ldd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .arg(binary)
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    anyhow::ensure!(
        output.status.success(),
        "cannot resolve debugfs shared libraries for isolated extraction"
    );
    let text = std::str::from_utf8(&output.stdout)?;
    anyhow::ensure!(
        !text.contains("not found"),
        "debugfs shared library is unavailable"
    );
    let mut paths = BTreeSet::new();
    for word in text.split_whitespace().filter(|word| word.starts_with('/')) {
        let path = PathBuf::from(word);
        anyhow::ensure!(
            ["/lib", "/lib64", "/usr/lib", "/usr/lib64"]
                .iter()
                .any(|root| path.starts_with(root)),
            "debugfs shared libraries must be installed in system library directories"
        );
        trusted_path(&path)?;
        paths.insert(path);
    }
    anyhow::ensure!(
        !paths.is_empty(),
        "debugfs requires a dynamically linked system installation"
    );
    Ok(paths.into_iter().collect())
}
