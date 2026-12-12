use super::Resolved;
use anyhow::Context;
use firemage_cli_support::{client_transport, toml_file};
use firemage_wire::Token;
use std::{
    fs::File,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub(crate) struct Saved {
    pub path: PathBuf,
    pub token: String,
    pub expires_at: i64,
}

pub(crate) struct Credential {
    pub token: Option<String>,
    pub saved: Option<Saved>,
}

pub(crate) fn lock(path: &Path, blocking: bool) -> anyhow::Result<File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(firemage_config::lock_path(path))?;
    if blocking {
        file.lock()?;
    } else {
        file.try_lock()
            .context("the session is being refreshed; retry")?;
    }
    Ok(file)
}

async fn async_lock(path: &Path) -> anyhow::Result<File> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || lock(&path, true)).await?
}

fn read(path: &Path, resolved: &Resolved) -> anyhow::Result<Token> {
    toml_file(path).with_context(|| {
        format!(
            "reading saved session {}; {}",
            path.display(),
            resolved.login_hint()
        )
    })
}

fn ensure_live(token: &Token, resolved: &Resolved) -> anyhow::Result<()> {
    anyhow::ensure!(
        token.expires_at > firemage_queries::now(),
        "saved session expired at Unix time {}; {}",
        token.expires_at,
        resolved.login_hint()
    );
    Ok(())
}

fn ensure_current(resolved: &Resolved) -> anyhow::Result<()> {
    if !resolved.session_override
        && let (Some(path), Some(name)) = (&resolved.config_path, &resolved.name)
    {
        let config = firemage_config::read(path, true)?;
        config.client.validate_profiles()?;
        let current = config
            .client
            .profile(name)
            .context("server profile changed; retry the command")?;
        anyhow::ensure!(
            super::store::same_settings(current, &resolved.snapshot)?,
            "server profile changed; retry the command before using its saved session"
        );
    }
    Ok(())
}

pub(crate) async fn credential(resolved: &Resolved, renew: bool) -> anyhow::Result<Credential> {
    read_credential(resolved, renew, false).await
}

pub(crate) async fn logout_credential(resolved: &Resolved) -> anyhow::Result<Credential> {
    read_credential(resolved, false, true).await
}

async fn read_credential(
    resolved: &Resolved,
    renew: bool,
    allow_expired: bool,
) -> anyhow::Result<Credential> {
    let settings = &resolved.settings;
    anyhow::ensure!(
        settings.authtoken.is_none() || settings.apitoken.is_none(),
        "choose one session token or API token, not both"
    );
    if let Some(value) = settings.authtoken.clone().or(settings.apitoken.clone()) {
        return Ok(Credential {
            token: Some(value.into_inner()),
            saved: None,
        });
    }
    let Some(path) = settings.auth_token_path.as_deref() else {
        return Ok(Credential {
            token: None,
            saved: None,
        });
    };
    let mut token = {
        let _lock = async_lock(path).await?;
        super::pending::ensure_clear(path)?;
        ensure_current(resolved)?;
        let token = read(path, resolved)?;
        if !allow_expired {
            ensure_live(&token, resolved)?;
        }
        token
    };
    if renew && token.expires_at < firemage_queries::now() + 300 {
        token = refresh_saved(resolved, false).await?;
    }
    Ok(Credential {
        token: Some(token.token.clone()),
        saved: Some(Saved {
            path: path.to_owned(),
            token: token.token,
            expires_at: token.expires_at,
        }),
    })
}

async fn refresh_saved(resolved: &Resolved, force: bool) -> anyhow::Result<Token> {
    let path = resolved
        .settings
        .auth_token_path
        .as_deref()
        .context("missing session path")?;
    let _lock = async_lock(path).await?;
    super::pending::ensure_clear(path)?;
    ensure_current(resolved)?;
    let latest = read(path, resolved)?;
    ensure_live(&latest, resolved)?;
    if !force && latest.expires_at >= firemage_queries::now() + 300 {
        return Ok(latest);
    }
    let client = client_transport::client(&resolved.settings, Some(latest.token)).await?;
    let token: Token = client
        .post("/v1/auth/refresh", &serde_json::json!({}))
        .await?;
    ensure_live(&token, resolved)?;
    firemage_config::write_private(path, toml::to_string(&token)?.as_bytes())?;
    Ok(token)
}

pub(crate) async fn refresh(resolved: &Resolved) -> anyhow::Result<(Token, bool)> {
    if resolved.settings.authtoken.is_none()
        && resolved.settings.apitoken.is_none()
        && resolved.settings.auth_token_path.is_some()
    {
        return Ok((refresh_saved(resolved, true).await?, true));
    }
    let credential = credential(resolved, false).await?;
    let client = client_transport::client(&resolved.settings, credential.token).await?;
    Ok((
        client
            .post("/v1/auth/refresh", &serde_json::json!({}))
            .await?,
        false,
    ))
}

pub(crate) async fn remove_if_matches(saved: &Saved) -> anyhow::Result<()> {
    let _lock = async_lock(&saved.path).await?;
    super::pending::ensure_clear(&saved.path)?;
    if saved.path.exists() {
        let current: Token = toml_file(&saved.path)?;
        if current.token == saved.token {
            std::fs::remove_file(&saved.path)?;
        }
    }
    Ok(())
}

pub(crate) fn derived(config: &Path, name: &str) -> PathBuf {
    config.with_extension(if name == "default" {
        "session.toml".into()
    } else {
        format!("session.{name}.toml")
    })
}

/// A missing path resolves through its parent. Resolving first, not checking first, keeps a
/// pending marker that another login removes meanwhile from failing this one.
pub(crate) fn canonical(path: &Path) -> anyhow::Result<PathBuf> {
    match std::fs::canonicalize(path) {
        Ok(resolved) => return Ok(resolved),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        Err(_) => {}
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(std::fs::canonicalize(parent)?.join(path.file_name().context("session path has no name")?))
}

pub(crate) fn destination(path: &Path) -> anyhow::Result<PathBuf> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(std::fs::canonicalize(parent)?.join(path.file_name().context("session path has no name")?))
}
