use crate::{FetchContext, checkout::checkout, transport};
use firemage_wire_assets::GitSourceOptions;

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
    firemage_wire_assets::validate_git_url(&source, &context.auth)?;
    options.validate()?;
    let operation = transport::operation(context);
    // The host only: a Git URL path can carry a token-bearing repository name.
    let host = url::Url::parse(&source)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    let checkout_work = move || -> anyhow::Result<GitCheckout> {
        let scratch = tempfile::Builder::new()
            .prefix("checkout-")
            .tempdir_in(&operation.context.scratch_dir)?;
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
    };
    // The error can name the remote, whose URL may carry a token.
    firemage_trace_context::Unit::new(firemage_trace_context::Operation::GitFetch)
        .run_reported(
            async {
                if let Some(host) = &host {
                    firemage_trace_context::note_peer(host, None);
                }
                tokio::task::spawn_blocking(firemage_trace_context::in_current_context_blocking(
                    checkout_work,
                ))
                .await?
            },
            |_| "git fetch failed",
        )
        .await
}
