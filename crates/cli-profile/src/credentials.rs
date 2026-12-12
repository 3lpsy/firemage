use crate::profile::{self, Resolved};
use anyhow::Context;
use firemage_cli_support::client_transport;
use firemage_wire::{Login, Token};
use std::{io::Write, path::Path};

pub fn username(value: Option<String>) -> anyhow::Result<String> {
    if let Some(value) = value {
        return Ok(value);
    }
    eprint!("Username: ");
    std::io::stderr().flush()?;
    let mut value = String::new();
    std::io::stdin().read_line(&mut value)?;
    Ok(value.trim().into())
}

pub async fn client(resolved: &Resolved, refresh: bool) -> anyhow::Result<firemage_client::Client> {
    let credential = profile::credential(resolved, refresh).await?;
    client_transport::client(&resolved.settings, credential.token).await
}

pub async fn login(
    refresh: bool,
    token_only: bool,
    resolved: Resolved,
    path: &Path,
) -> anyhow::Result<()> {
    let mut settings = resolved.settings.clone();
    let (credential, already_saved) = if refresh {
        profile::refresh(&resolved).await?
    } else {
        // Acquiring an identity never authenticates with a profile's existing credential.
        let client = client_transport::client(&settings, None).await?;
        let credential = if settings.oidc.unwrap_or(false) {
            crate::oidc::login(&client, &settings).await?
        } else {
            anyhow::ensure!(
                !settings.password_stdin.unwrap_or(false) || settings.username.is_some(),
                "password-stdin requires a username option, environment variable or config value"
            );
            let username = username(settings.username.clone())?;
            settings.username = Some(username.clone());
            let password = if settings.password_stdin.unwrap_or(false) {
                use std::io::Read;
                let mut value = String::new();
                std::io::stdin().take(1026).read_to_string(&mut value)?;
                value.trim_end_matches(['\r', '\n']).to_owned()
            } else {
                rpassword::prompt_password("Password: ")?
            };
            client
                .post("/v1/auth/login", &Login { username, password })
                .await?
        };
        (credential, false)
    };
    if token_only {
        println!("{}", credential.token);
        return Ok(());
    }
    let name = resolved.name.as_deref().unwrap_or("default");
    if resolved.snapshot.url != settings.url && resolved.snapshot.url.is_some() {
        eprintln!("Server profile {name} now uses a different URL.");
    }
    profile::save_login(
        path,
        name,
        settings,
        &credential,
        already_saved.then_some(&resolved.snapshot),
    )?;
    eprintln!(
        "Logged in as profile {name}. Configuration saved to {}",
        path.display()
    );
    Ok(())
}

pub async fn logout(resolved: &Resolved) -> anyhow::Result<()> {
    let settings = &resolved.settings;
    let credential = profile::session::logout_credential(resolved).await?;
    if let Some(saved) = &credential.saved
        && saved.expires_at <= firemage_queries::now()
    {
        profile::remove_if_matches(saved).await?;
        return Ok(());
    }
    let client = client_transport::client(settings, credential.token).await?;
    let _: serde_json::Value = client
        .post("/v1/auth/logout", &serde_json::Value::Null)
        .await?;
    if let Some(saved) = credential.saved
        && let Err(error) = profile::remove_if_matches(&saved).await
    {
        eprintln!("Session revoked, but its saved file could not be removed: {error}");
    }
    Ok(())
}

pub async fn save_api_key(
    resolved: &Resolved,
    path: &Path,
    name: String,
    expires_at: i64,
    scope: firemage_wire::ApiTokenScope,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        resolved.explicit,
        "--save requires an explicitly selected server profile with -s NAME"
    );
    firemage_wire::ensure_name(&name)?;
    anyhow::ensure!(
        expires_at > firemage_queries::now(),
        "expiration must be a future Unix timestamp"
    );
    let profile_name = resolved.name.as_deref().context("missing server profile")?;
    let credential = profile::credential(resolved, true).await?;
    let client = client_transport::client(&resolved.settings, credential.token).await?;
    let token: Token = client
        .post(
            "/v1/apitokens",
            &firemage_wire::CreateApiToken {
                name,
                expires_at,
                scope,
            },
        )
        .await?;
    anyhow::ensure!(
        token
            .token
            .strip_prefix("fm_api_")
            .is_some_and(|value| value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
            && token.expires_at == expires_at,
        "server returned an invalid API credential"
    );
    let retained = profile::save_api_key(
        path,
        profile_name,
        &resolved.snapshot,
        &token.token,
        credential.saved.as_ref(),
    )
    .context(
        "API key was created but could not be saved; revoke it using apitoken list and delete",
    )?;
    eprintln!(
        "API key saved for profile {profile_name}; expires at Unix time {}.",
        token.expires_at
    );
    if retained {
        eprintln!(
            "The previous session is no longer used. Its private file and server session are retained until expiry."
        );
    }
    Ok(())
}
