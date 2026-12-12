use super::*;

fn draft() -> ProxyDraft {
    ProxyDraft {
        alias: " exit ".into(),
        url: "https://proxy.example.com:3129".into(),
        ..ProxyDraft::default()
    }
}

#[test]
fn input_reports_the_alias_before_url_errors() {
    let empty = ProxyDraft {
        url: "not a url".into(),
        ..ProxyDraft::default()
    };
    assert_eq!(
        empty.input(None).unwrap_err(),
        "Enter a unique proxy alias."
    );
    let credentials = ProxyDraft {
        url: "https://user:secret@proxy.example.com:3129".into(),
        ..draft()
    };
    assert!(credentials.input(None).is_err());
}

/// A new alias follows the rule; an edit may keep the stored one.
#[test]
fn input_applies_the_alias_rule_unless_the_alias_is_kept() {
    let legacy = ProxyDraft {
        alias: "corp proxy".into(),
        ..draft()
    };
    assert_eq!(
        legacy.input(None).unwrap_err(),
        "upstream proxy alias must be 1-63 letters, digits or dashes, starting and ending with a letter or digit"
    );
    assert!(legacy.input(Some("corp proxy")).is_ok());
}

#[test]
fn input_omits_empty_credentials_and_prefers_the_ca_secret() {
    let mut proxy = draft();
    proxy.username = json!("");
    proxy.pem = "-----BEGIN CERTIFICATE-----".into();
    let body = proxy.input(None).unwrap();
    assert_eq!(body["alias"], "exit");
    assert!(body["proxy"].get("username").is_none() && body["proxy"].get("password").is_none());
    assert_eq!(body["proxy"]["ca_pem"], proxy.pem);
    assert!(body["ca_secret"].is_null());

    proxy.username = json!("runner");
    proxy.password = "proxy-password".into();
    proxy.ca = "proxy-ca".into();
    let body = proxy.input(None).unwrap();
    assert_eq!(
        body["proxy"]["password"],
        json!({"secret": "proxy-password"})
    );
    assert!(body["proxy"].get("ca_pem").is_none());
    assert_eq!(body["ca_secret"], "proxy-ca");
}

#[test]
fn summaries_describe_each_section() {
    let mut proxy = draft();
    assert_eq!(proxy.connection_summary(), "HTTPS · proxy.example.com:3129");
    assert_eq!(proxy.authentication_summary(), "None");
    assert_eq!(proxy.tls_summary(), "System trust");
    proxy.url = "socks5://gateway.example.com:1080/".into();
    proxy.username = json!({"secret": "proxy-user"});
    proxy.password = "proxy-password".into();
    proxy.pem = "pem".into();
    assert_eq!(
        proxy.connection_summary(),
        "SOCKS5 · gateway.example.com:1080"
    );
    assert_eq!(proxy.authentication_summary(), "Username · Password secret");
    assert_eq!(proxy.tls_summary(), "Existing CA certificates");
    proxy.ca = "proxy-ca".into();
    assert_eq!(proxy.tls_summary(), "CA secret · proxy-ca");
}

#[test]
fn socks_proxy_dns_and_udp_survive_edits_and_incompatible_schemes_are_rejected() {
    let stored = json!({"alias":"gateway","proxy":{"url":"socks5://proxy.example.com:1080","dns":"proxy","udp":{}}});
    let mut draft = ProxyDraft::new(&stored);
    draft.alias = "gateway-renamed".into();
    let body = draft.input(Some("gateway")).unwrap();
    assert_eq!(body["proxy"], stored["proxy"]);
    draft.url = "https://proxy.example.com:8443".into();
    assert!(draft.input(Some("gateway")).is_err());
    draft.udp = false;
    assert!(draft.input(Some("gateway")).is_ok());
}
