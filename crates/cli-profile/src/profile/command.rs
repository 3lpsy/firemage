use super::{Command, Resolved, manage};
use anyhow::Context;
use firemage_cli_support::{print, toml_file};
use firemage_config::{Client, ClientForm};
use serde_json::{Value, json};
use std::path::Path;

fn view(name: Option<&str>, default: bool, settings: &Client) -> Value {
    let session = settings.auth_token_path.as_ref().map(|path| {
        let expires = toml_file::<firemage_wire::Token>(path)
            .ok()
            .map(|token| token.expires_at);
        json!({"path":path,"expires_at":expires})
    });
    json!({
        "name":name,"default":default,
        "url":firemage_redact::redact_url_str(settings.url.as_deref().unwrap_or(firemage_config::DEFAULT_URL)),
        "client_socket":settings.client_socket,"ca_cert":settings.ca_cert,
        "oidc":settings.oidc,"username":settings.username,"session":session,
        "authentication":if settings.apitoken.is_some(){"api-token"}
            else if settings.authtoken.is_some(){"session-token"}
            else if session.is_some(){"saved-session"}else{"none"},
    })
}

pub fn run(
    command: Command,
    path: &Path,
    client: &Client,
    resolved: Option<&Resolved>,
) -> anyhow::Result<()> {
    match command {
        Command::List => {
            let default = client.default_profile_name();
            let mut profiles: Vec<_> = if matches!(client.form(), ClientForm::Single) {
                vec![view(Some("default"), true, client)]
            } else {
                client
                    .profiles
                    .iter()
                    .map(|(name, profile)| {
                        view(
                            Some(name.as_str()),
                            default == Some(name.as_str()),
                            profile.as_client(),
                        )
                    })
                    .collect()
            };
            profiles.sort_by_key(|profile| {
                (
                    !profile["default"].as_bool().unwrap_or(false),
                    profile["name"].as_str().unwrap_or("").to_owned(),
                )
            });
            print(&profiles)
        }
        Command::Show => {
            let resolved = resolved.context("profile show needs resolved settings")?;
            let mut value = view(
                resolved.name.as_deref(),
                resolved.name.as_deref() == client.default_profile_name(),
                &resolved.settings,
            );
            value["overridden"] = json!(resolved.overridden);
            print(&value)
        }
        Command::Default { name } => manage::set_default(path, &name),
        Command::Rename { old, new } => manage::rename(path, &old, &new),
        Command::Remove { name } => manage::remove(path, &name),
    }
}
