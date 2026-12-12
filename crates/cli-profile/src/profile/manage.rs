use super::{session, store};
use anyhow::Context;
use firemage_config::{ClientForm, Config, ProfileName};
use std::{
    fs::File,
    path::{Path, PathBuf},
};
use toml::Value;

fn name(value: &str) -> anyhow::Result<()> {
    ProfileName::new(value).map_err(anyhow::Error::msg)?;
    Ok(())
}

fn config(document: &Value) -> anyhow::Result<Config> {
    Ok(firemage_redact::from_toml(&toml::to_string(document)?)?)
}

pub(crate) fn set_default(path: &Path, selected: &str) -> anyhow::Result<()> {
    name(selected)?;
    store::edit(path, |document| {
        let config = config(document)?;
        anyhow::ensure!(
            config.client.profile(selected).is_some(),
            "unknown server profile"
        );
        if config.client.form() != ClientForm::Single {
            store::table(document)?.insert("default".into(), Value::String(selected.into()));
        }
        Ok(())
    })
}

struct SessionMove {
    old: PathBuf,
    new: PathBuf,
    committed: bool,
    _locks: Vec<File>,
}

impl Drop for SessionMove {
    fn drop(&mut self) {
        if !self.committed && std::fs::hard_link(&self.new, &self.old).is_ok() {
            let _ = std::fs::remove_file(&self.new);
        }
    }
}

pub(crate) fn rename(path: &Path, old: &str, new: &str) -> anyhow::Result<()> {
    name(old)?;
    name(new)?;
    anyhow::ensure!(old != new, "profile names must differ");
    let moved = store::edit(path, |document| {
        let config = config(document)?;
        let profile = config
            .client
            .profile(old)
            .context("unknown server profile")?;
        anyhow::ensure!(
            config.client.profile(new).is_none(),
            "target server profile already exists"
        );
        let mut moved = None;
        let mut replacement = None;
        if let Some(session_path) = &profile.auth_token_path {
            let derived = session::derived(path, old);
            if session::destination(session_path)? == session::destination(&derived)? {
                store::ensure_session_path(path, old, session_path, &config.client)?;
                super::pending::ensure_clear(session_path)?;
                let target = session::derived(path, new);
                store::ensure_session_path(path, old, &target, &config.client)?;
                anyhow::ensure!(!target.exists(), "target session file already exists");
                let locks = vec![
                    session::lock(session_path, false)?,
                    session::lock(&target, false)?,
                ];
                replacement = Some(session::destination(&target)?);
                if session_path.exists() {
                    std::fs::hard_link(session_path, &target)?;
                    if let Err(error) = std::fs::remove_file(session_path) {
                        let _ = std::fs::remove_file(&target);
                        return Err(error.into());
                    }
                    moved = Some(SessionMove {
                        old: session_path.clone(),
                        new: target,
                        committed: false,
                        _locks: locks,
                    });
                }
            }
        }
        let client = store::table(document)?;
        let profiles = store::profiles(client)?;
        let mut value = profiles.remove(old).context("unknown server profile")?;
        if let Some(replacement) = replacement {
            value
                .as_table_mut()
                .context("profile must be a table")?
                .insert(
                    "auth_token_path".into(),
                    Value::String(replacement.to_string_lossy().into()),
                );
        }
        profiles.insert(new.into(), value);
        if client.get("default").and_then(Value::as_str) == Some(old) {
            client.insert("default".into(), Value::String(new.into()));
        }
        Ok(moved)
    })?;
    if let Some(mut moved) = moved {
        moved.committed = true;
    }
    Ok(())
}

pub(crate) fn remove(path: &Path, selected: &str) -> anyhow::Result<()> {
    name(selected)?;
    let pending = store::edit(path, |document| {
        let config = config(document)?;
        let profile = config
            .client
            .profile(selected)
            .context("unknown server profile")?;
        let mut pending = None;
        if let Some(session_path) = &profile.auth_token_path {
            if session::destination(session_path)?
                == session::destination(&session::derived(path, selected))?
            {
                store::ensure_session_path(path, selected, session_path, &config.client)?;
                pending = Some((session_path.clone(), session::lock(session_path, false)?));
            } else {
                eprintln!("Kept chosen session file {}.", session_path.display());
            }
        }
        let client = store::table(document)?;
        if config.client.form() == ClientForm::Single {
            client.clear();
        } else {
            store::profiles(client)?.remove(selected);
            if client.get("default").and_then(Value::as_str) == Some(selected) {
                client.remove("default");
                eprintln!(
                    "Removed the default pointer; select a profile with -s or profile default NAME."
                );
            }
        }
        Ok(pending)
    })?;
    if let Some((path, _lock)) = pending {
        if path.exists() {
            std::fs::remove_file(&path).with_context(|| {
                format!(
                    "profile removed, but could not remove session file {}",
                    path.display()
                )
            })?;
        }
        super::pending::clear(&path)?;
    }
    Ok(())
}
