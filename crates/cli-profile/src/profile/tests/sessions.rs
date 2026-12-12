use super::*;
use crate::credentials;
use crate::profile::{session, store};
use crate::test_http::Server;
use firemage_cli_support::toml_file;
use serde_json::json;
use std::path::Path;

fn settings(server: &Server, dir: &Path) -> Client {
    let ca = dir.join("ca.pem");
    std::fs::write(&ca, server.ca.as_ref().unwrap()).unwrap();
    Client {
        url: Some(format!("https://{}", server.address)),
        ca_cert: Some(ca),
        ..Default::default()
    }
}

fn save_session(path: &Path, value: &str, expires_at: i64) {
    let token = firemage_wire::Token {
        token: value.into(),
        expires_at,
    };
    firemage_config::write_private(path, toml::to_string(&token).unwrap().as_bytes()).unwrap();
}

#[tokio::test]
async fn expired_sessions_are_refused_without_a_request_and_logout_removes_them_locally() {
    let server = Server::http(true, |_, _| panic!("expired session made a request")).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.toml");
    save_session(&path, "expired", firemage_queries::now() - 1);
    let mut config = settings(&server, dir.path());
    config.auth_token_path = Some(path.clone());
    let resolved = resolved(config);
    let error = credentials::client(&resolved, true)
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("firemage login -s build"));
    assert!(!error.contains("expired\""));
    assert!(server.requests.lock().await.is_empty());
    credentials::logout(&resolved).await.unwrap();
    assert!(!path.exists());
    assert!(server.requests.lock().await.is_empty());
}

#[tokio::test]
async fn forced_saved_refresh_writes_the_rotated_token_but_inline_refresh_writes_nothing() {
    let expires = firemage_queries::now() + 3600;
    let server = Server::http(true, move |request, _| {
        assert!(request.starts_with("POST /v1/auth/refresh "));
        json!({"token":"rotated","expires_at":expires})
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.toml");
    save_session(&path, "original", expires);
    let mut config = settings(&server, dir.path());
    config.auth_token_path = Some(path.clone());
    let resolved = resolved(config.clone());
    let (token, saved) = session::refresh(&resolved).await.unwrap();
    assert!(saved);
    assert_eq!(token.token, "rotated");
    assert_eq!(
        toml_file::<firemage_wire::Token>(&path).unwrap().token,
        "rotated"
    );
    config.authtoken = Some("inline".to_owned().into());
    let (_, saved) = session::refresh(&super::resolved(config)).await.unwrap();
    assert!(!saved);
    assert_eq!(
        toml_file::<firemage_wire::Token>(&path).unwrap().token,
        "rotated"
    );
    let requests = server.requests.lock().await;
    assert_eq!(requests.len(), 2);
    assert!(requests[0].contains("Bearer original"));
    assert!(requests[1].contains("Bearer inline"));
}

#[tokio::test]
async fn logout_never_refreshes_and_deletes_only_the_revoked_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.toml");
    save_session(&path, "original", firemage_queries::now() + 10);
    let changed_path = path.clone();
    let server = Server::http(true, move |request, _| {
        assert!(request.starts_with("POST /v1/auth/logout "));
        save_session(
            &changed_path,
            "concurrent-login",
            firemage_queries::now() + 3600,
        );
        serde_json::Value::Null
    })
    .await;
    let mut config = settings(&server, dir.path());
    config.auth_token_path = Some(path.clone());
    credentials::logout(&resolved(config.clone()))
        .await
        .unwrap();
    assert_eq!(
        toml_file::<firemage_wire::Token>(&path).unwrap().token,
        "concurrent-login"
    );
    config.authtoken = Some("".to_owned().into());
    credentials::logout(&resolved(config)).await.unwrap();
    assert!(path.exists());
    assert_eq!(server.requests.lock().await.len(), 2);
}

#[tokio::test]
async fn successful_logout_deletes_saved_file_and_failed_logout_keeps_it() {
    for fail in [false, true] {
        let server = Server::http(true, move |_, _| {
            if fail {
                json!({"error":"refused"})
            } else {
                serde_json::Value::Null
            }
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        save_session(&path, "original", firemage_queries::now() + 3600);
        let mut config = settings(&server, dir.path());
        config.auth_token_path = Some(path.clone());
        assert_eq!(credentials::logout(&resolved(config)).await.is_err(), fail);
        assert_eq!(path.exists(), fail);
    }
}

#[tokio::test]
async fn stale_profile_snapshot_refuses_a_replacement_servers_session() {
    let old_server = Server::http(true, |_, _| panic!("stale command contacted old server")).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    store::save_login(
        &path,
        "build",
        settings(&old_server, dir.path()),
        &token("old-server-session"),
        None,
    )
    .unwrap();
    let stored = firemage_config::read(&path, true).unwrap();
    let old = crate::profile::resolve(
        &selected("build"),
        Client::default(),
        &stored.client,
        &path,
        crate::profile::Mode::Command,
    )
    .unwrap();
    store::save_login(
        &path,
        "build",
        Client {
            url: Some("https://replacement.example".into()),
            ..Default::default()
        },
        &token("replacement-server-session"),
        None,
    )
    .unwrap();
    assert!(credentials::client(&old, true).await.is_err());
    assert!(session::refresh(&old).await.is_err());
    assert!(credentials::logout(&old).await.is_err());
    assert!(old_server.requests.lock().await.is_empty());
}

#[tokio::test]
async fn interrupted_session_writes_fail_closed_until_a_fresh_login_repairs_them() {
    let server = Server::http(true, |request, _| {
        assert!(request.contains("Bearer repaired-session"));
        json!({"username":"repaired"})
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    store::save_login(
        &path,
        "build",
        settings(&server, dir.path()),
        &token("original-session"),
        None,
    )
    .unwrap();
    let config = firemage_config::read(&path, true).unwrap();
    let profile = config.client.profile("build").unwrap().clone();
    let session = profile.auth_token_path.as_ref().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "profile::tests::storage::interrupted_write_child",
        ])
        .env("FIREMAGE_TEST_SESSION", session)
        .output()
        .unwrap();
    assert!(status.status.success());
    assert!(crate::profile::pending::path(session).is_file());
    assert!(
        credentials::client(&resolved(profile.clone()), true)
            .await
            .is_err()
    );
    assert!(server.requests.lock().await.is_empty());
    store::save_login(
        &path,
        "build",
        profile.clone(),
        &token("repaired-session"),
        None,
    )
    .unwrap();
    assert!(!crate::profile::pending::path(session).exists());
    let client = credentials::client(&resolved(profile), true).await.unwrap();
    let me: serde_json::Value = client.get("/v1/me").await.unwrap();
    assert_eq!(me["username"], "repaired");
}

#[tokio::test]
async fn api_key_save_refuses_an_identity_replaced_during_its_creation_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let session = path.with_extension("session.build.toml");
    let changed = session.clone();
    let expires = firemage_queries::now() + 86400;
    let server = Server::http(true, move |request, _| {
        assert!(request.starts_with("POST /v1/apitokens "));
        save_session(
            &changed,
            "different-identity",
            firemage_queries::now() + 3600,
        );
        json!({"token":format!("fm_api_{}","a".repeat(64)),"expires_at":expires})
    })
    .await;
    store::save_login(
        &path,
        "build",
        settings(&server, dir.path()),
        &token("original-identity"),
        None,
    )
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    let config = firemage_config::read(&path, true).unwrap();
    let resolved = resolved(config.client.profile("build").unwrap().clone());
    assert!(
        credentials::save_api_key(
            &resolved,
            &path,
            "workstation".into(),
            expires,
            Default::default()
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        toml_file::<firemage_wire::Token>(&session).unwrap().token,
        "different-identity"
    );
}

#[tokio::test]
async fn login_and_authtoken_acquisition_never_attach_a_profiles_saved_api_key() {
    let provider=Server::http(true,|request,_| {
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        if request.starts_with("POST /device ") {
            json!({"verification_uri":"https://login.example/activate","user_code":"ABCD","device_code":"device","interval":1,"expires_in":20})
        } else { json!({"id_token":"fresh-identity"}) }
    }).await;
    let issuer = format!("https://{}", provider.address);
    let api=Server::http(false,move|request,_| {
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        if request.starts_with("GET /v1/auth/oidc ") {
            json!({"client_id":"cli-fixture","device_authorization_endpoint":format!("{issuer}/device"),"token_endpoint":format!("{issuer}/token")})
        } else { json!({"token":"fresh-session","expires_at":firemage_queries::now()+3600}) }
    }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let ca = dir.path().join("oidc-ca.pem");
    std::fs::write(&ca, provider.ca.as_ref().unwrap()).unwrap();
    let mut client = Client::default();
    client.profiles.insert(
        "build".parse().unwrap(),
        firemage_config::NamedProfile::new(Client {
            url: Some(format!("http://{}", api.address)),
            oidc: Some(true),
            apitoken: Some("stored-api-key".to_owned().into()),
            client_oidc: Some(firemage_config::ClientOidc {
                proxy: None,
                ca_cert: Some(ca),
            }),
            ..Default::default()
        })
        .unwrap(),
    );
    firemage_config::write_private(
        &path,
        toml::to_string(&firemage_config::Config {
            client,
            ..Default::default()
        })
        .unwrap()
        .as_bytes(),
    )
    .unwrap();
    for token_only in [true, false] {
        let before = std::fs::read(&path).unwrap();
        let config = firemage_config::read(&path, true).unwrap();
        let resolved = crate::profile::resolve(
            &selected("build"),
            Client::default(),
            &config.client,
            &path,
            crate::profile::Mode::Login { refresh: false },
        )
        .unwrap();
        credentials::login(false, token_only, resolved, &path)
            .await
            .unwrap();
        if token_only {
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }
    let after = firemage_config::read(&path, true).unwrap();
    let profile = after.client.profile("build").unwrap();
    assert!(profile.apitoken.is_none());
    assert_eq!(
        toml_file::<firemage_wire::Token>(profile.auth_token_path.as_deref().unwrap())
            .unwrap()
            .token,
        "fresh-session"
    );
    assert_eq!(api.requests.lock().await.len(), 4);
    assert_eq!(provider.requests.lock().await.len(), 4);
}

#[tokio::test]
async fn generated_api_key_replaces_only_selected_profile_session_and_is_used_after_session_disappears()
 {
    let expires = firemage_queries::now() + 86400;
    let key = format!("fm_api_{}", "a".repeat(64));
    let response_key = key.clone();
    let server = Server::http(true, move |request, _| {
        if request.starts_with("POST /v1/apitokens ") {
            assert!(request.contains("Bearer signed-in-session"));
            json!({"token":response_key,"expires_at":expires})
        } else {
            assert!(request.starts_with("GET /v1/me "));
            assert!(request.contains(&format!("Bearer {response_key}")));
            json!({"username":"signed-in-user"})
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    store::save_login(
        &path,
        "build",
        settings(&server, dir.path()),
        &token("signed-in-session"),
        None,
    )
    .unwrap();
    store::save_login(
        &path,
        "lab",
        Client {
            url: Some("https://other.example".into()),
            ..Default::default()
        },
        &token("other-user-session"),
        None,
    )
    .unwrap();
    crate::profile::manage::set_default(&path, "lab").unwrap();
    let before = firemage_config::read(&path, true).unwrap();
    let old = before
        .client
        .profile("build")
        .unwrap()
        .auth_token_path
        .clone()
        .unwrap();
    let other = before
        .client
        .profile("lab")
        .unwrap()
        .auth_token_path
        .clone()
        .unwrap();
    credentials::save_api_key(
        &resolved(before.client.profile("build").unwrap().clone()),
        &path,
        "workstation".into(),
        expires,
        Default::default(),
    )
    .await
    .unwrap();
    let after = firemage_config::read(&path, true).unwrap();
    assert_eq!(after.client.default_profile_name(), Some("lab"));
    assert_eq!(
        toml_file::<firemage_wire::Token>(&other).unwrap().token,
        "other-user-session"
    );
    assert!(old.exists());
    std::fs::remove_file(&old).unwrap();
    let build = after.client.profile("build").unwrap();
    assert!(build.auth_token_path.is_none());
    assert!(build.authtoken.is_none());
    assert_eq!(build.apitoken.as_ref().unwrap().expose(), &key);
    let client = credentials::client(&resolved(build.clone()), true)
        .await
        .unwrap();
    let me: serde_json::Value = client.get("/v1/me").await.unwrap();
    assert_eq!(me["username"], "signed-in-user");
    assert_eq!(server.requests.lock().await.len(), 2);
}
