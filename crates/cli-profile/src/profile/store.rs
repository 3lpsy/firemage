use super::{session, session_write::SessionWrite};
use anyhow::Context;
use firemage_cli_support::toml_file;
use firemage_config::{Client, Config};
use firemage_wire::Token;
use std::{os::unix::fs::OpenOptionsExt, path::Path};
use toml::{Table, Value};

pub(crate) fn edit<T>(
    path: &Path,
    action: impl FnOnce(&mut Value) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    anyhow::ensure!(
        session::destination(path)? != session::destination(&firemage_config::lock_path(path))?,
        "configuration path collides with its own lock; choose another --config path"
    );
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(firemage_config::lock_path(path))?;
    file.lock()?;
    let mut document: Value = match std::fs::read_to_string(path) {
        Ok(text) => firemage_redact::from_toml(&text)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Table(Table::new()),
        Err(error) => return Err(error.into()),
    };
    let result = action(&mut document)?;
    let text = toml::to_string_pretty(&document)?;
    let _: Config = firemage_redact::from_toml(&text)?;
    firemage_config::write_private(path, text.as_bytes())?;
    Ok(result)
}

pub(crate) fn table(document: &mut Value) -> anyhow::Result<&mut Table> {
    document
        .as_table_mut()
        .context("configuration must be a table")?
        .entry("client")
        .or_insert_with(|| Value::Table(Table::new()))
        .as_table_mut()
        .context("client must be a table")
}

fn form(table: &Table) -> bool {
    table.contains_key("profiles") || table.contains_key("default")
}

pub(crate) fn profiles(table: &mut Table) -> anyhow::Result<&mut Table> {
    if !form(table) {
        let single = std::mem::take(table);
        let mut profiles = Table::new();
        if !single.is_empty() {
            profiles.insert("default".into(), Value::Table(single));
            table.insert("default".into(), Value::String("default".into()));
        }
        table.insert("profiles".into(), Value::Table(profiles));
    }
    table
        .entry("profiles")
        .or_insert_with(|| Value::Table(Table::new()))
        .as_table_mut()
        .context("profiles must be a table")
}

pub(crate) fn profile_mut<'a>(table: &'a mut Table, name: &str) -> anyhow::Result<&'a mut Table> {
    if !form(table) && name == "default" {
        return Ok(table);
    }
    profiles(table)?
        .get_mut(name)
        .context("unknown server profile")?
        .as_table_mut()
        .context("profile must be a table")
}

fn parsed(document: &Value) -> anyhow::Result<Config> {
    Ok(firemage_redact::from_toml(&toml::to_string(document)?)?)
}

pub(crate) fn ensure_session_path(
    config_path: &Path,
    name: &str,
    path: &Path,
    client: &Client,
) -> anyhow::Result<()> {
    let reserved = |path: &Path| -> anyhow::Result<Vec<std::path::PathBuf>> {
        [
            path.to_owned(),
            firemage_config::lock_path(path),
            super::pending::path(path),
        ]
        .iter()
        .map(|path| session::canonical(path))
        .collect()
    };
    let candidates = reserved(path)?;
    anyhow::ensure!(
        candidates
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == candidates.len(),
        "session path collides with its own lock or pending marker"
    );
    let configuration = [
        session::canonical(config_path)?,
        session::canonical(&firemage_config::lock_path(config_path))?,
    ];
    anyhow::ensure!(
        candidates.iter().all(|path| !configuration.contains(path)),
        "session path collides with the configuration or its lock"
    );
    let entries: Vec<_> = if client.profiles.is_empty()
        && !matches!(client.form(), firemage_config::ClientForm::Profiles)
    {
        vec![("default", client)]
    } else {
        client
            .profiles
            .iter()
            .map(|(name, profile)| (name.as_str(), profile.as_client()))
            .collect()
    };
    for (other, profile) in entries {
        if other != name
            && let Some(held) = &profile.auth_token_path
        {
            let held = reserved(held)?;
            anyhow::ensure!(
                candidates.iter().all(|path| !held.contains(path)),
                "session file belongs to server profile \"{other}\"; choose another --auth-token-path"
            );
        }
    }
    Ok(())
}

pub(crate) fn same_settings(left: &Client, right: &Client) -> anyhow::Result<bool> {
    Ok(Value::try_from(left)? == Value::try_from(right)?
        && left.authtoken.as_ref().map(|v| v.expose())
            == right.authtoken.as_ref().map(|v| v.expose()))
}

pub(crate) fn save_login(
    config_path: &Path,
    name: &str,
    mut settings: Client,
    token: &Token,
    refreshed: Option<&Client>,
) -> anyhow::Result<()> {
    edit(config_path, |document| {
        let config = parsed(document)?;
        config.client.validate_profiles()?;
        let path = settings
            .auth_token_path
            .clone()
            .unwrap_or_else(|| session::derived(config_path, name));
        ensure_session_path(config_path, name, &path, &config.client)?;
        let session_lock = session::lock(&path, false)?;
        if let Some(expected) = refreshed {
            let current = config
                .client
                .profile(name)
                .context("server profile disappeared while refreshing; retry")?;
            let saved: Token = toml_file(&path)?;
            anyhow::ensure!(
                same_settings(current, expected)? && saved.token == token.token,
                "server profile or saved session changed while refreshing; retry"
            );
        }
        settings.auth_token_path = Some(session::destination(&path)?);
        settings
            .url
            .get_or_insert_with(|| firemage_config::DEFAULT_URL.into());
        settings.authtoken = None;
        settings.apitoken = None;
        let value = Value::try_from(&settings)?;
        let client = table(document)?;
        if !form(client) && name == "default" {
            *client = value.try_into()?;
        } else {
            profiles(client)?.insert(name.to_owned(), value);
            if !client.contains_key("default") {
                client.insert("default".into(), Value::String(name.into()));
            }
        }
        let _: Config = parsed(document)?;
        if refreshed.is_none() {
            SessionWrite::replace(&path, toml::to_string(token)?.as_bytes(), session_lock)
        } else {
            Ok(SessionWrite::hold(session_lock))
        }
    })?
    .commit()?;
    Ok(())
}

pub(crate) fn save_api_key(
    config_path: &Path,
    name: &str,
    expected: &Client,
    token: &str,
    saved: Option<&session::Saved>,
) -> anyhow::Result<bool> {
    let (retained, _session) = edit(config_path, |document| {
        let config = parsed(document)?;
        config.client.validate_profiles()?;
        let current = config
            .client
            .profile(name)
            .context("server profile disappeared; API key was not saved")?;
        anyhow::ensure!(
            same_settings(current, expected)?,
            "server profile changed while creating the API key; key was not saved"
        );
        let session_lock = if let Some(saved) = saved {
            let lock = session::lock(&saved.path, false)?;
            super::pending::ensure_clear(&saved.path)?;
            let current: Token = toml_file(&saved.path)?;
            anyhow::ensure!(
                current.token == saved.token,
                "saved session changed while creating the API key; key was not saved"
            );
            Some(lock)
        } else {
            None
        };
        let profile = profile_mut(table(document)?, name)?;
        let retained = profile.remove("auth_token_path").is_some();
        profile.remove("authtoken");
        profile.insert("apitoken".into(), Value::String(token.into()));
        Ok((retained, session_lock))
    })?;
    Ok(retained)
}
