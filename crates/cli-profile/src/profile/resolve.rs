use super::select::{FIELDS, Inputs};
use anyhow::Context;
use clap::parser::ValueSource;
use firemage_config::{Client, ClientForm};
use std::path::Path;

#[derive(Clone, Copy)]
pub enum Mode {
    Command,
    Inspect,
    Mint,
    Login { refresh: bool },
}

pub struct Resolved {
    pub settings: Client,
    pub name: Option<String>,
    pub explicit: bool,
    pub overridden: Vec<&'static str>,
    pub session_override: bool,
    pub snapshot: Client,
    pub config_path: Option<std::path::PathBuf>,
}

impl Resolved {
    pub fn login_hint(&self) -> String {
        if self.session_override {
            "log in again with the same FIREMAGE_AUTH_TOKEN_PATH or --auth-token-path".into()
        } else if self.name.as_deref().is_some_and(|name| name != "default") || self.explicit {
            format!(
                "run: firemage login -s {}",
                self.name.as_deref().unwrap_or("default")
            )
        } else {
            "run: firemage login".into()
        }
    }
}

pub fn resolve(
    inputs: &Inputs,
    overrides: Client,
    stored: &Client,
    path: &Path,
    mode: Mode,
) -> anyhow::Result<Resolved> {
    stored.validate_profiles()?;
    let selection = inputs.name()?;
    let login = matches!(mode, Mode::Login { .. });
    let profile_form = matches!(stored.form(), ClientForm::Profiles);
    let name = selection
        .or_else(|| stored.default_profile_name())
        .or_else(|| login.then_some("default"));
    let strict = selection.is_some() || (login && profile_form);
    if strict {
        for (id, flag, variable) in FIELDS.iter().take(9) {
            anyhow::ensure!(
                !inputs.environment.contains(variable),
                "server profile selection conflicts with {variable}; unset it, or omit -s to use the environment"
            );
            let minting = matches!(mode, Mode::Login { refresh: false });
            anyhow::ensure!(
                inputs.fields.get(id) != Some(&ValueSource::CommandLine)
                    || (minting && !matches!(*id, "authtoken" | "apitoken")),
                "selected profiles take --{flag} only on login without --refresh; token overrides require an unselected command"
            );
        }
    }
    let mut base = name
        .and_then(|name| stored.profile(name))
        .cloned()
        .unwrap_or_default();
    let snapshot = base.clone();
    if let Some(selected) = selection
        && stored.profile(selected).is_none()
        && !matches!(mode, Mode::Login { refresh: false })
    {
        anyhow::bail!(
            "no server profile \"{}\" in {}; create it with: firemage login -s {} --url URL",
            selected,
            path.display(),
            selected
        );
    }
    let explicit_connection = FIELDS
        .iter()
        .take(5)
        .any(|(id, _, _)| inputs.fields.contains_key(id));
    anyhow::ensure!(
        !profile_form || name.is_some() || explicit_connection,
        "no default server profile; choose one with -s or set one with: firemage profile default NAME"
    );
    if overrides.authtoken.is_some() || overrides.apitoken.is_some() {
        base.authtoken = None;
        base.apitoken = None;
    }
    let settings = overrides.merge(base);
    anyhow::ensure!(
        settings.authtoken.is_none() || settings.apitoken.is_none(),
        "choose one session token or API token, not both"
    );
    let name = name.map(str::to_owned);
    if matches!(mode, Mode::Command)
        && profile_form
        && name.is_some()
        && settings.authtoken.is_none()
        && settings.apitoken.is_none()
        && settings.auth_token_path.is_none()
    {
        anyhow::bail!(
            "server profile has no saved credential; run: firemage login -s {}",
            name.as_deref().context("profile name")?
        );
    }
    Ok(Resolved {
        settings,
        name,
        explicit: selection.is_some(),
        overridden: FIELDS
            .iter()
            .filter_map(|(id, _, _)| inputs.fields.contains_key(id).then_some(*id))
            .collect(),
        session_override: inputs.fields.contains_key("auth_token_path"),
        snapshot,
        config_path: Some(path.to_owned()),
    })
}
