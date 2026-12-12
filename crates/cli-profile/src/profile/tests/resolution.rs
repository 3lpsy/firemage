use super::*;
use crate::profile::{Mode, resolve};
use clap::parser::ValueSource;
use std::path::Path;

fn run(input: &Inputs, overrides: Client, stored: &Client, mode: Mode) -> anyhow::Result<Resolved> {
    resolve(input, overrides, stored, Path::new("config.toml"), mode)
}

#[test]
fn explicit_profiles_isolate_routes_and_credentials_from_default_and_environment() {
    let stored = config(
        "[client]\ndefault='lab'\n[client.profiles.lab]\nurl='https://lab.example'\napitoken='lab-key'\n[client.profiles.build]\nurl='https://build.example'\napitoken='build-key'\n",
    );
    let resolved = run(
        &selected("build"),
        Client::default(),
        &stored,
        Mode::Command,
    )
    .unwrap();
    assert_eq!(
        resolved.settings.url.as_deref(),
        Some("https://build.example")
    );
    assert_eq!(resolved.settings.apitoken.unwrap().expose(), "build-key");
    for (_, _, variable) in crate::profile::select::FIELDS.iter().take(9) {
        let mut input = selected("build");
        input.environment.insert(variable);
        let error = run(&input, Client::default(), &stored, Mode::Command)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains(variable));
        assert!(!error.contains("build-key"));
    }
}

#[test]
fn only_minting_login_accepts_selected_connection_flags_and_preferences_still_override() {
    let stored = config("[client.profiles.build]\nurl='https://build.example'\napitoken='key'\n");
    for (id, _, _) in crate::profile::select::FIELDS.iter().take(9) {
        let mut input = selected("build");
        input.fields.insert(id, ValueSource::CommandLine);
        let accepted = !matches!(*id, "authtoken" | "apitoken");
        assert_eq!(
            run(
                &input,
                Client::default(),
                &stored,
                Mode::Login { refresh: false }
            )
            .is_ok(),
            accepted
        );
        assert!(run(&input, Client::default(), &stored, Mode::Command).is_err());
        assert!(
            run(
                &input,
                Client::default(),
                &stored,
                Mode::Login { refresh: true }
            )
            .is_err()
        );
    }
    let overrides = Client {
        username: Some("another-user".into()),
        oidc: Some(false),
        ..Default::default()
    };
    let resolved = run(&selected("build"), overrides, &stored, Mode::Mint).unwrap();
    assert_eq!(resolved.settings.username.as_deref(), Some("another-user"));
    assert_eq!(resolved.settings.oidc, Some(false));
}

#[test]
fn legacy_override_precedence_includes_empty_tokens_without_using_stored_api_key() {
    let stored = config("[client]\nurl='https://first.example'\napitoken='stored-key'\n");
    let override_token = Client {
        url: Some("https://override.example".into()),
        authtoken: Some("".to_owned().into()),
        ..Default::default()
    };
    let resolved = run(&Inputs::default(), override_token, &stored, Mode::Command).unwrap();
    assert_eq!(
        resolved.settings.url.as_deref(),
        Some("https://override.example")
    );
    assert_eq!(resolved.settings.authtoken.unwrap().expose(), "");
    assert!(resolved.settings.apitoken.is_none());
    let both = Client {
        authtoken: Some("session".to_owned().into()),
        apitoken: Some("api".to_owned().into()),
        ..Default::default()
    };
    assert!(run(&Inputs::default(), both, &stored, Mode::Command).is_err());
}

#[test]
fn no_default_never_silently_selects_a_profile_and_login_environment_cannot_repoint_it() {
    let stored = config("[client.profiles.build]\nurl='https://build.example'\napitoken='key'\n");
    assert!(
        run(
            &Inputs::default(),
            Client::default(),
            &stored,
            Mode::Command
        )
        .is_err()
    );
    let mut input = Inputs::default();
    input.fields.insert("server_url", ValueSource::EnvVariable);
    input.environment.insert("FIREMAGE_URL");
    let overrides = Client {
        url: Some("https://script.example".into()),
        ..Default::default()
    };
    assert_eq!(
        run(&input, overrides.clone(), &stored, Mode::Command)
            .unwrap()
            .settings
            .url,
        overrides.url
    );
    assert!(run(&input, overrides, &stored, Mode::Login { refresh: false }).is_err());
    assert!(
        run(
            &selected("missing"),
            Client::default(),
            &stored,
            Mode::Command
        )
        .is_err()
    );
    assert!(
        run(
            &selected("missing"),
            Client::default(),
            &stored,
            Mode::Login { refresh: false }
        )
        .is_ok()
    );
    assert!(
        run(
            &selected("missing"),
            Client::default(),
            &stored,
            Mode::Login { refresh: true }
        )
        .is_err()
    );
    assert!(
        run(
            &Inputs::default(),
            Client::default(),
            &config("[client.profiles]"),
            Mode::Command
        )
        .is_err()
    );
}

#[test]
fn profile_inspection_can_report_missing_credentials_and_minting_does_not_need_them() {
    let stored = config("[client.profiles.build]\nurl='https://build.example'\n");
    assert!(
        run(
            &selected("build"),
            Client::default(),
            &stored,
            Mode::Inspect
        )
        .is_ok()
    );
    assert!(run(&selected("build"), Client::default(), &stored, Mode::Mint).is_ok());
    assert!(
        run(
            &selected("build"),
            Client::default(),
            &stored,
            Mode::Command
        )
        .is_err()
    );
}
