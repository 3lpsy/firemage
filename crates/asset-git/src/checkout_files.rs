use crate::transport::Operation;
use std::path::Path;

pub(crate) fn sanitize(
    directory: &Path,
    source: &str,
    branch: Option<&str>,
    ssh_username: Option<&str>,
) -> anyhow::Result<()> {
    let git = directory.join(".git");
    for path in [
        "hooks",
        "logs",
        "info",
        "FETCH_HEAD",
        "ORIG_HEAD",
        "description",
    ] {
        let file = git.join(path);
        if file.is_dir() {
            std::fs::remove_dir_all(file)?;
        } else if file.exists() {
            std::fs::remove_file(file)?;
        }
    }
    let mut remote = url::Url::parse(source)?;
    if remote.scheme() == "ssh" && remote.username().is_empty() {
        remote
            .set_username(ssh_username.unwrap_or_default())
            .map_err(|_| firemage_errors::invalid!("invalid Git SSH username"))?;
    }
    remote.set_query(None);
    remote.set_fragment(None);
    let escaped = remote.as_str().replace('\\', "\\\\").replace('"', "\\\"");
    std::fs::write(
        git.join("config"),
        format!(
            "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n[remote \"origin\"]\n\turl = \"{escaped}\"\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n"
        ),
    )?;
    if let Some(branch) = branch {
        use std::io::Write;
        let escaped = branch.replace('\\', "\\\\").replace('"', "\\\"");
        let mut config = std::fs::OpenOptions::new()
            .append(true)
            .open(git.join("config"))?;
        writeln!(
            config,
            "[branch \"{escaped}\"]\n\tremote = origin\n\tmerge = \"refs/heads/{escaped}\""
        )?;
    }
    Ok(())
}

pub(crate) fn validate_tree(
    repo: &git2::Repository,
    tree: &git2::Tree<'_>,
    operation: &Operation,
    depth: usize,
) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(depth < 64, "Git tree exceeds nesting limit");
    for entry in tree {
        operation.ensure_active()?;
        if entry.name_bytes().eq_ignore_ascii_case(b".gitmodules") {
            firemage_errors::ensure_valid!(
                matches!(entry.filemode(), 0o100644 | 0o100755),
                "Git .gitmodules must be a regular file"
            );
        }
        let count = operation
            .entries
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        firemage_errors::ensure_valid!(count <= 100_000, "Git checkout entry limit exceeded");
        if entry.kind() == Some(git2::ObjectType::Tree) {
            validate_tree(repo, &repo.find_tree(entry.id())?, operation, depth + 1)?;
        } else if entry.kind() == Some(git2::ObjectType::Blob) {
            let size = repo.odb()?.read_header(entry.id())?.0 as u64;
            let total = operation
                .expanded
                .fetch_add(size, std::sync::atomic::Ordering::Relaxed)
                .saturating_add(size);
            firemage_errors::ensure_valid!(
                total <= operation.context.maximum_bytes,
                "expanded Git checkout exceeds asset limit"
            );
            if entry.name_bytes().eq_ignore_ascii_case(b".gitmodules") {
                crate::gitmodules::validate(repo.find_blob(entry.id())?.content())?;
            }
        }
    }
    Ok(())
}
