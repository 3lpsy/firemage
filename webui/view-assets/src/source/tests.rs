use super::{SourceForm, auth_model::HeaderForm};
use serde_json::json;

#[test]
fn source_edit_retains_hidden_url_and_preserves_secret_references() {
    let source = json!({"url":"https://example.com/file?token=REDACTED", "source_kind":"url",
        "connection":{"route":{"kind":"direct"}}, "sha256":null,
        "auth":{"headers":{"X-Token":{"secret":"service-token","prefix":"Bearer "}},
            "basic":{"username_secret":"user","password_secret":"password"}}});
    // Use the wire representation so the fixture tracks the existing connection contract.
    let mut source = source;
    source["connection"] =
        serde_json::to_value(firemage_wire::OutboundConnection::direct()).unwrap();
    let mut form = SourceForm::from_view(&source).unwrap();
    let body = form.update_body(9).unwrap();
    assert!(body["url"].is_null());
    assert_eq!(body["revision"], 9);
    assert_eq!(
        body["auth"]["headers"]["x-token"]["secret"],
        "service-token"
    );
    assert_eq!(body["auth"]["headers"]["x-token"]["prefix"], "Bearer ");
    assert_eq!(body["auth"]["basic"]["password_secret"], "password");
    form.url = "https://example.com/new".into();
    assert_eq!(
        form.update_body(9).unwrap()["url"],
        "https://example.com/new"
    );
}

#[test]
fn duplicate_headers_and_conflicting_auth_do_not_silently_overwrite() {
    let mut form = SourceForm::default();
    form.auth.headers = vec![
        HeaderForm {
            name: "X-Token".into(),
            secret: "one".into(),
            prefix: String::new(),
        },
        HeaderForm {
            name: "x-token".into(),
            secret: "two".into(),
            prefix: String::new(),
        },
    ];
    assert!(form.body().unwrap_err().contains("unique"));
    form.auth.headers.clear();
    form.auth.basic = true;
    form.auth.sigv4 = true;
    assert!(form.body().unwrap_err().contains("Authorization"));
}

#[test]
fn commit_pin_and_ssh_trust_round_trip_without_becoming_a_branch() {
    let mut view = json!({"source_kind":"git", "url":"ssh://git@example.com/repo.git",
        "git":{"reference":{"kind":"commit","commit":"0123456789012345678901234567890123456789"},"submodules":true},
        "auth":{"ssh":{"username":"git","private_key_secret":"repo-key","passphrase_secret":"key-pass",
            "host_key":{"mode":"known_hosts","known_hosts":"example.com ssh-ed25519 test"}}}});
    view["connection"] = serde_json::to_value(firemage_wire::OutboundConnection::direct()).unwrap();
    let form = SourceForm::from_view(&view).unwrap();
    let body = form.update_body(2).unwrap();
    assert_eq!(body["git"], view["git"]);
    assert_eq!(body["auth"]["ssh"], view["auth"]["ssh"]);
    assert_eq!(body["reset_host_key"], false);
}

#[test]
fn switching_to_url_omits_hidden_ssh_auth_without_losing_the_git_draft() {
    let mut form = SourceForm {
        is_git: true,
        url: "ssh://git@example.com/team/repo.git".into(),
        ..Default::default()
    };
    form.auth.ssh = true;
    form.auth.private_key_secret = "repo-key".into();
    let mut git = form.body().unwrap();
    git["alias"] = json!("repo");
    serde_json::from_value::<firemage_wire::FileAssetGitImport>(git)
        .unwrap()
        .validate()
        .unwrap();

    form.is_git = false;
    form.url = "https://example.com/config.toml".into();
    let mut url = form.body().unwrap();
    url["alias"] = json!("config");
    url["filename"] = json!("config.toml");
    assert!(url["auth"].get("ssh").is_none());
    serde_json::from_value::<firemage_wire::FileAssetImport>(url)
        .unwrap()
        .validate()
        .unwrap();

    form.is_git = true;
    assert_eq!(
        form.body().unwrap()["auth"]["ssh"]["private_key_secret"],
        "repo-key"
    );
}
