use crate::checkout_files::{sanitize, validate_tree};
use crate::{
    FetchContext,
    transport::{self, Operation},
};
use firemage_wire::{GitReference, GitSourceOptions};
use std::{path::Path, sync::Arc};

pub struct GitCheckout {
    pub file: tempfile::NamedTempFile,
    pub size_bytes: u64,
    pub sha256: String,
    pub resolved_commit: String,
}

pub async fn fetch(
    source: String,
    options: GitSourceOptions,
    context: FetchContext,
    output: tempfile::NamedTempFile,
) -> anyhow::Result<GitCheckout> {
    firemage_wire::validate_git_url(&source, &context.auth)?;
    options.validate()?;
    let operation = transport::operation(context);
    tokio::task::spawn_blocking(move || {
        let scratch = tempfile::tempdir()?;
        let mut repositories = 0;
        let commit = checkout(
            &operation,
            &source,
            &options.reference,
            options.submodules,
            scratch.path(),
            0,
            &mut repositories,
        )
        .map_err(crate::failure::without_libgit2_text)?;
        let (file, size_bytes, sha256) =
            crate::archive::create(scratch.path(), output, &operation)?;
        operation.ensure_active()?;
        Ok(GitCheckout {
            file,
            size_bytes,
            sha256,
            resolved_commit: commit,
        })
    })
    .await?
}

fn checkout(
    operation: &Arc<Operation>,
    source: &str,
    reference: &GitReference,
    submodules: bool,
    directory: &Path,
    depth: usize,
    repositories: &mut usize,
) -> anyhow::Result<String> {
    *repositories += 1;
    anyhow::ensure!(
        depth <= 8 && *repositories <= 64,
        "Git submodule recursion limit exceeded"
    );
    let registration = transport::register(operation.clone(), source)?;
    let repo = git2::Repository::init_opts(
        directory,
        git2::RepositoryInitOptions::new().external_template(false),
    )?;
    let mut remote = repo.remote_anonymous(&registration.url)?;
    let mut callbacks = git2::RemoteCallbacks::new();
    callbacks.transfer_progress(|progress| {
        operation.ensure_active().is_ok()
            && progress.received_bytes() as u64 <= operation.context.maximum_bytes
            && progress.total_objects() <= 100_000
    });
    let mut options = git2::FetchOptions::new();
    options
        .remote_callbacks(callbacks)
        .download_tags(git2::AutotagOption::None);
    let requested = match reference {
        GitReference::DefaultBranch => "HEAD".into(),
        GitReference::Branch { name } => format!("refs/heads/{name}"),
        GitReference::Tag { name } => format!("refs/tags/{name}"),
        GitReference::Commit { commit } => commit.clone(),
    };
    let refspecs = if matches!(reference, GitReference::Commit { .. }) {
        vec![
            "+refs/heads/*:refs/remotes/origin/*".to_owned(),
            "+refs/tags/*:refs/tags/*".to_owned(),
        ]
    } else {
        vec![format!("+{requested}:refs/firemage/input")]
    };
    remote
        .fetch(
            &refspecs.iter().map(String::as_str).collect::<Vec<_>>(),
            Some(&mut options),
            None,
        )
        .map_err(|error| operation.fetch_error(&error))?;
    let object = if let GitReference::Commit { commit } = reference {
        repo.find_object(git2::Oid::from_str(commit)?, Some(git2::ObjectType::Commit))?
    } else {
        repo.revparse_single("refs/firemage/input")?
    };
    let commit = object.peel_to_commit()?;
    if let GitReference::Commit { commit: pin } = reference {
        anyhow::ensure!(
            commit.id().to_string().eq_ignore_ascii_case(pin),
            "Git commit pin mismatch"
        );
    }
    let odb = repo.odb()?;
    let mut expanded = 0u64;
    let mut objects = 0usize;
    let mut valid = true;
    odb.foreach(|id| {
        objects += 1;
        let size = odb
            .read_header(*id)
            .map(|entry| entry.0 as u64)
            .unwrap_or(u64::MAX);
        expanded = expanded.saturating_add(size);
        valid = objects <= 100_000
            && expanded <= operation.context.maximum_bytes
            && operation.ensure_active().is_ok();
        valid
    })?;
    anyhow::ensure!(valid, "Git object content exceeds asset limits");
    drop(odb);
    let branch = match reference {
        GitReference::Branch { name } => Some(name.clone()),
        GitReference::DefaultBranch => remote.default_branch().ok().and_then(|name| {
            name.as_str()
                .and_then(|name| name.strip_prefix("refs/heads/"))
                .map(str::to_owned)
        }),
        _ => None,
    };
    validate_tree(&repo, &commit.tree()?, operation, 0)?;
    let mut checkout_options = git2::build::CheckoutBuilder::new();
    checkout_options.force().disable_filters(true);
    checkout_options
        .notify_on(git2::CheckoutNotificationType::all())
        .notify(|_, _, _, _, _| operation.ensure_active().is_ok());
    repo.checkout_tree(commit.as_object(), Some(&mut checkout_options))?;
    if let Some(branch) = &branch {
        repo.reference(
            &format!("refs/heads/{branch}"),
            commit.id(),
            true,
            "asset fetch",
        )?;
        repo.reference(
            &format!("refs/remotes/origin/{branch}"),
            commit.id(),
            true,
            "asset fetch",
        )?;
        repo.set_head(&format!("refs/heads/{branch}"))?;
    } else {
        repo.set_head_detached(commit.id())?;
    }
    if submodules {
        for child in repo.submodules()? {
            let path = child.path();
            anyhow::ensure!(
                !path.is_absolute()
                    && path
                        .components()
                        .all(|component| matches!(component, std::path::Component::Normal(_))),
                "invalid Git submodule path"
            );
            let raw = child
                .url()
                .ok_or_else(|| anyhow::anyhow!("Git submodule URL missing"))?;
            let url = if raw.starts_with("./") || raw.starts_with("../") {
                {
                    let mut base = url::Url::parse(source)?;
                    base.set_path(&format!("{}/", base.path().trim_end_matches('/')));
                    base.set_query(None);
                    base.join(raw)?.to_string()
                }
            } else {
                firemage_wire::normalize_git_url(raw)?
            };
            let parent = url::Url::parse(source)?;
            let nested = url::Url::parse(&url)?;
            let same_origin = parent.scheme() == nested.scheme()
                && parent
                    .host_str()
                    .zip(nested.host_str())
                    .is_some_and(|(left, right)| left.eq_ignore_ascii_case(right))
                && parent.port_or_known_default().unwrap_or(22)
                    == nested.port_or_known_default().unwrap_or(22)
                && (parent.scheme() != "ssh"
                    || operation.context.auth.ssh.as_ref().is_some_and(|auth| {
                        [parent.username(), nested.username()]
                            .into_iter()
                            .all(|username| username.is_empty() || username == auth.username)
                    }));
            let nested_operation = if same_origin {
                operation.clone()
            } else {
                anyhow::ensure!(
                    nested.scheme() == "https",
                    "cross-origin SSH submodule requires separate credentials"
                );
                let mut context = operation.context.clone();
                context.auth = Default::default();
                Arc::new(Operation {
                    context,
                    handle: operation.handle.clone(),
                    deadline: operation.deadline,
                    transferred: operation.transferred.clone(),
                    expanded: operation.expanded.clone(),
                    pack_expanded: operation.pack_expanded.clone(),
                    entries: operation.entries.clone(),
                    failure: operation.failure.clone(),
                    cause: operation.cause.clone(),
                })
            };
            firemage_wire::validate_git_url(&url, &nested_operation.context.auth)?;
            let oid = child
                .head_id()
                .ok_or_else(|| anyhow::anyhow!("Git submodule gitlink missing"))?;
            checkout(
                &nested_operation,
                &url,
                &GitReference::Commit {
                    commit: oid.to_string(),
                },
                true,
                &directory.join(path),
                depth + 1,
                repositories,
            )?;
        }
    }
    let resolved = commit.id().to_string();
    drop(commit);
    drop(object);
    drop(remote);
    drop(repo);
    sanitize(
        directory,
        source,
        branch.as_deref(),
        operation
            .context
            .auth
            .ssh
            .as_ref()
            .map(|auth| auth.username.as_str()),
    )?;
    Ok(resolved)
}
