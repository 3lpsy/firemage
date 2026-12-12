use super::*;
use crate::profile::{manage, session, store};
use firemage_cli_support::toml_file;
use std::{os::unix::fs::PermissionsExt, path::Path};

fn read(path: &Path) -> Client {
    firemage_config::read(path, true).unwrap().client
}
fn login(path: &Path, name: &str, settings: Client) {
    store::save_login(path, name, settings, &token("session"), None).unwrap();
}

#[test]
fn login_converts_single_form_without_dropping_other_credentials_or_server_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path,"[server]\ndata_dir='/var/lib/example'\n[client]\nurl='https://first.example'\napitoken='first-key'\n").unwrap();
    login(
        &path,
        "build",
        Client {
            url: Some("https://build.example".into()),
            ..Default::default()
        },
    );
    let client = read(&path);
    assert_eq!(client.default_profile_name(), Some("default"));
    assert_eq!(
        client
            .profile("default")
            .unwrap()
            .apitoken
            .as_ref()
            .unwrap()
            .expose(),
        "first-key"
    );
    assert!(client.profile("build").unwrap().apitoken.is_none());
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("/var/lib/example")
    );
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
        0
    );
    assert!(dir.path().join("config.session.build.toml").is_file());
}

#[test]
fn concurrent_logins_keep_every_profile_and_first_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::thread::scope(|scope| {
        for index in 0..8 {
            let path = &path;
            scope.spawn(move || {
                login(
                    path,
                    &format!("worker-{index}"),
                    Client {
                        url: Some(format!("https://worker-{index}.example")),
                        ..Default::default()
                    },
                );
            });
        }
    });
    let client = read(&path);
    assert_eq!(client.profiles.len(), 8);
    assert!(
        client
            .profiles
            .contains_key(client.default_profile_name().unwrap())
    );
    for index in 0..8 {
        assert_eq!(
            client
                .profile(&format!("worker-{index}"))
                .unwrap()
                .url
                .as_deref(),
            Some(format!("https://worker-{index}.example").as_str())
        );
    }
}

#[test]
fn refused_session_aliases_and_busy_locks_leave_config_and_sessions_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    login(&path, "first", Client::default());
    let shared = read(&path)
        .profile("first")
        .unwrap()
        .auth_token_path
        .clone()
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    let session_before = std::fs::read(&shared).unwrap();
    for token_path in [
        &shared,
        &path,
        &dir.path().join("config.session"),
        &dir.path().join("chosen.lock"),
    ] {
        let settings = Client {
            auth_token_path: Some(token_path.clone()),
            ..Default::default()
        };
        assert!(store::save_login(&path, "second", settings, &token("replacement"), None).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read(&shared).unwrap(), session_before);
    }
    let _lock = session::lock(&shared, false).unwrap();
    let settings = read(&path).profile("first").unwrap().clone();
    assert!(store::save_login(&path, "first", settings, &token("replacement"), None).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn rename_and_remove_handle_only_derived_sessions_and_keep_pointer_consistent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    login(&path, "default", Client::default());
    assert_eq!(read(&path).form(), firemage_config::ClientForm::Single);
    manage::rename(&path, "default", "build").unwrap();
    let client = read(&path);
    assert_eq!(client.default_profile_name(), Some("build"));
    assert!(!dir.path().join("config.session.toml").exists());
    assert!(dir.path().join("config.session.build.toml").is_file());
    let chosen = dir.path().join("chosen.toml");
    login(
        &path,
        "lab",
        Client {
            auth_token_path: Some(chosen.clone()),
            ..Default::default()
        },
    );
    manage::set_default(&path, "lab").unwrap();
    manage::rename(&path, "lab", "remote").unwrap();
    assert_eq!(
        read(&path)
            .profile("remote")
            .unwrap()
            .auth_token_path
            .as_ref(),
        Some(&chosen)
    );
    manage::remove(&path, "remote").unwrap();
    assert!(chosen.exists());
    assert_eq!(read(&path).default_profile_name(), None);
    manage::remove(&path, "build").unwrap();
    assert!(!dir.path().join("config.session.build.toml").exists());
    assert_eq!(read(&path).form(), firemage_config::ClientForm::Profiles);
    assert!(read(&path).profiles.is_empty());
}

#[test]
fn rename_refuses_occupied_targets_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    login(&path, "build", Client::default());
    let target = session::derived(&path, "lab");
    std::fs::write(&target, "precious").unwrap();
    assert!(manage::rename(&path, "build", "lab").is_err());
    assert!(read(&path).profile("build").is_some());
    assert_eq!(std::fs::read_to_string(target).unwrap(), "precious");
}

#[test]
#[ignore = "subprocess helper for interrupted-session acceptance"]
fn interrupted_write_child() {
    let path = std::path::PathBuf::from(std::env::var_os("FIREMAGE_TEST_SESSION").unwrap());
    let _guard = crate::profile::session_write::SessionWrite::replace(
        &path,
        toml::to_string(&token("interrupted-session"))
            .unwrap()
            .as_bytes(),
        session::lock(&path, false).unwrap(),
    )
    .unwrap();
    std::process::exit(0);
}

#[test]
fn private_session_sidecars_cannot_overwrite_config_or_another_profile() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("session.pending");
    let candidate = dir.path().join("session");
    assert!(
        store::ensure_session_path(&config_path, "build", &candidate, &Client::default()).is_err()
    );
    let mut client = Client::default();
    client.profiles.insert(
        "other".parse().unwrap(),
        firemage_config::NamedProfile::new(Client {
            auth_token_path: Some(dir.path().join("session.pending")),
            ..Default::default()
        })
        .unwrap(),
    );
    assert!(
        store::ensure_session_path(
            &dir.path().join("config.toml"),
            "build",
            &candidate,
            &client
        )
        .is_err()
    );
}

#[test]
fn config_lock_filename_is_refused_before_the_file_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom.lock");
    std::fs::write(&path, "[client]\nurl='https://first.example'\n").unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(
        store::save_login(
            &path,
            "build",
            Client::default(),
            &token("replacement"),
            None
        )
        .is_err()
    );
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn configuration_commit_failure_restores_the_session_before_releasing_its_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    login(&path, "build", Client::default());
    let session = read(&path)
        .profile("build")
        .unwrap()
        .auth_token_path
        .clone()
        .unwrap();
    let before = std::fs::read(&session).unwrap();
    let result = store::edit(&path, |_| {
        let guard = crate::profile::session_write::SessionWrite::replace(
            &session,
            toml::to_string(&token("replacement")).unwrap().as_bytes(),
            session::lock(&session, false)?,
        )?;
        std::fs::remove_file(&path)?;
        std::fs::create_dir(&path)?;
        Ok(guard)
    });
    assert!(result.is_err());
    assert_eq!(std::fs::read(&session).unwrap(), before);
    assert!(session::lock(&session, false).is_ok());
}

#[test]
fn saving_api_key_preserves_other_profiles_and_default_and_detects_concurrent_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path,"[client]\ndefault='lab'\n[client.profiles.lab]\nurl='https://lab.example'\nauthtoken='lab-session'\n[client.profiles.build]\nurl='https://build.example'\nauthtoken='build-session'\n").unwrap();
    let snapshot = read(&path).profile("build").unwrap().clone();
    store::save_api_key(&path, "build", &snapshot, "new-key", None).unwrap();
    let client = read(&path);
    assert_eq!(client.default_profile_name(), Some("lab"));
    assert_eq!(
        client
            .profile("lab")
            .unwrap()
            .authtoken
            .as_ref()
            .unwrap()
            .expose(),
        "lab-session"
    );
    let build = client.profile("build").unwrap();
    assert_eq!(build.apitoken.as_ref().unwrap().expose(), "new-key");
    assert!(build.authtoken.is_none());
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
        0
    );
    let before = std::fs::read(&path).unwrap();
    assert!(store::save_api_key(&path, "build", &snapshot, "stale-key", None).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn refresh_login_does_not_overwrite_a_newer_rotated_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    login(&path, "build", Client::default());
    let settings = read(&path).profile("build").unwrap().clone();
    let session = settings.auth_token_path.as_deref().unwrap();
    firemage_config::write_private(
        session,
        toml::to_string(&token("newer")).unwrap().as_bytes(),
    )
    .unwrap();
    assert!(
        store::save_login(
            &path,
            "build",
            settings.clone(),
            &token("older"),
            Some(&settings)
        )
        .is_err()
    );
    assert_eq!(
        toml_file::<firemage_wire::Token>(session).unwrap().token,
        "newer"
    );
}

#[test]
fn refresh_save_refuses_changed_profile_and_symlink_replacement_records_the_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    login(
        &path,
        "build",
        Client {
            url: Some("https://first.example".into()),
            ..Default::default()
        },
    );
    let snapshot = read(&path).profile("build").unwrap().clone();
    login(
        &path,
        "build",
        Client {
            url: Some("https://second.example".into()),
            ..Default::default()
        },
    );
    let before = std::fs::read(&path).unwrap();
    assert!(
        store::save_login(
            &path,
            "build",
            snapshot.clone(),
            &token("session"),
            Some(&snapshot)
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let chosen = dir.path().join("chosen.toml");
    let foreign = dir.path().join("foreign.toml");
    std::fs::write(&foreign, toml::to_string(&token("foreign")).unwrap()).unwrap();
    std::os::unix::fs::symlink(&foreign, &chosen).unwrap();
    login(
        &path,
        "lab",
        Client {
            auth_token_path: Some(chosen.clone()),
            ..Default::default()
        },
    );
    assert_eq!(
        read(&path).profile("lab").unwrap().auth_token_path.as_ref(),
        Some(&chosen)
    );
    assert!(!chosen.is_symlink());
    assert_eq!(
        toml_file::<firemage_wire::Token>(&chosen).unwrap().token,
        "session"
    );
    assert_eq!(
        toml_file::<firemage_wire::Token>(&foreign).unwrap().token,
        "foreign"
    );
}
