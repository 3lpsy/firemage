use firemage_egress_policy::{
    Decision, EgressPolicy, HttpProxy, HttpRule, HttpScheme, RuleAction, SchemeMatch,
    canonical_path, is_path_prefix_match,
};

fn rule(path_prefix: &str, action: RuleAction) -> HttpRule {
    HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: None,
        action,
        headers: Default::default(),
        signing: None,
        host: "api.example.com".into(),
        port: None,
        scheme: SchemeMatch::Https,
        methods: Vec::new(),
        path_prefix: path_prefix.into(),
        allowed_ips: Vec::new(),
        timeout_secs: None,
    }
}

#[test]
fn canonical_paths_decode_unreserved_escapes_and_collapse_slashes() {
    for (raw, canonical) in [
        ("/v1/releases/%64elete", "/v1/releases/delete"),
        ("/v1/releases//delete", "/v1/releases/delete"),
        ("//v1///releases/", "/v1/releases/"),
        ("/a%7e%2D%5f", "/a~-_"),
        ("/a%3b%20b", "/a%3B%20b"),
        ("/", "/"),
    ] {
        assert_eq!(canonical_path(raw).unwrap(), canonical, "{raw}");
    }
}

#[test]
fn canonical_paths_reject_ambiguous_spellings() {
    for raw in [
        "v1",
        "/v1/releases;x/delete",
        "/v1/releases/%2fdelete",
        "/v1/releases/%5Cdelete",
        "/v1/%00",
        "/v1/%2564elete",
        "/v1/%zz",
        "/v1/%6",
        "/v1/./delete",
        "/v1/%2e%2E/delete",
        "/v1\\delete",
        "/v1/\u{e9}",
        "/v1/%0a",
    ] {
        assert!(canonical_path(raw).is_err(), "{raw:?}");
    }
}

#[test]
fn escaped_slashes_stay_escaped_between_plain_parts() {
    for (raw, canonical) in [
        ("/npm/@scope%2fname", "/npm/@scope%2Fname"),
        ("/@s%2Fn/-/n-1.0.0.tgz", "/@s%2Fn/-/n-1.0.0.tgz"),
        ("/a%2f%62/", "/a%2Fb/"),
    ] {
        assert_eq!(canonical_path(raw).unwrap(), canonical, "{raw}");
    }
    // An upstream that decodes %2F would traverse, collapse or misread each of these.
    for raw in [
        "/npm/..%2F..%2Fadmin",
        "/npm/a%2F.%2Fb",
        "/npm/a%2F%2e%2E",
        "/npm/%2Fa",
        "/npm/a%2F",
        "/npm/a%2F%2Fb",
        "/npm/a%2F%5Cb",
        "/npm/a%2F%252Fb",
        "/npm/a%2F%7F",
        "/npm/a%2F%09b",
    ] {
        assert!(canonical_path(raw).is_err(), "{raw:?}");
    }
}

#[test]
fn escaped_slashes_neither_widen_allows_nor_bypass_denies() {
    let proxy = HttpProxy {
        port: 3128,
        rules: vec![
            rule("/npm", RuleAction::Allow),
            rule("/v1/releases", RuleAction::Allow),
            rule("/npm/private/admin", RuleAction::Deny),
        ],
        upstream_ca_pem: None,
    };
    let decide = |path: &str| {
        let path = canonical_path(path).unwrap();
        proxy.decide(
            HttpScheme::Https,
            "api.example.com",
            443,
            "GET",
            &path,
            None,
        )
    };
    assert_eq!(decide("/npm/@scope%2fname"), Decision::Allow(0));
    assert_eq!(decide("/npm/private%2Fadministrator"), Decision::Allow(0));
    for path in ["/v1%2Freleases", "/v1%2Freleases/1", "/npm%2F@scope"] {
        assert_eq!(decide(path), Decision::Deny(None), "{path}");
    }
    for path in [
        "/npm/private%2Fadmin",
        "/npm/PRIVATE%2fAdmin%2Fx",
        "/npm%2Fprivate%2Fadmin",
    ] {
        assert_eq!(decide(path), Decision::Deny(Some(2)), "{path}");
    }
}

#[test]
fn prefixes_match_on_segment_boundaries() {
    assert!(is_path_prefix_match("/v1/releases", "/v1/releases", false));
    assert!(is_path_prefix_match(
        "/v1/releases",
        "/v1/releases/1",
        false
    ));
    assert!(!is_path_prefix_match(
        "/v1/releases",
        "/v1/releasesX",
        false
    ));
    assert!(is_path_prefix_match("/v1/", "/v1/x", false));
    assert!(!is_path_prefix_match("/v1/", "/v1", false));
    assert!(is_path_prefix_match("/", "/anything", false));
    assert!(!is_path_prefix_match("/v1/Releases", "/v1/releases", false));
    assert!(is_path_prefix_match("/v1/Releases", "/v1/releases", true));
}

#[test]
fn deny_rules_catch_equivalent_spellings() {
    let proxy = HttpProxy {
        port: 3128,
        rules: vec![
            rule("/v1/releases", RuleAction::Allow),
            rule("/v1/releases/delete", RuleAction::Deny),
        ],
        upstream_ca_pem: None,
    };
    let decide = |path: &str| {
        let path = canonical_path(path).unwrap();
        proxy.decide(
            HttpScheme::Https,
            "api.example.com",
            443,
            "POST",
            &path,
            None,
        )
    };
    assert_eq!(decide("/v1/releases/1"), Decision::Allow(0));
    for path in [
        "/v1/releases/delete",
        "/v1/releases/%64elete",
        "/v1/releases//delete",
        "/v1/releases/DELETE",
        "/v1/releases/delete/x",
    ] {
        assert_eq!(decide(path), Decision::Deny(Some(1)), "{path}");
    }
    assert_eq!(decide("/v1/releasesX"), Decision::Deny(None));
    assert_eq!(decide("/v1/releases/deleted"), Decision::Allow(0));
}

#[test]
fn deny_rules_cover_percent_encoded_reserved_characters() {
    for (literal, encoded) in [
        ("private@tenant", "private%40tenant"),
        ("private:tenant", "private%3atenant"),
        ("private+tenant", "private%2Btenant"),
        ("private,tenant", "private%2ctenant"),
        ("private=tenant", "private%3Dtenant"),
        ("private$tenant", "private%24tenant"),
        ("private&tenant", "private%26tenant"),
        ("private!tenant", "private%21tenant"),
        ("private'tenant", "private%27tenant"),
        ("private(tenant)", "private%28tenant%29"),
    ] {
        let denied = format!("/files/{literal}");
        let mut proxy = HttpProxy {
            port: 3128,
            rules: vec![rule("/files", RuleAction::Allow)],
            upstream_ca_pem: None,
        };
        let path = canonical_path(&format!("/files/{encoded}")).unwrap();
        let decide = |proxy: &HttpProxy, path: &str| {
            proxy.decide(HttpScheme::Https, "api.example.com", 443, "GET", path, None)
        };
        assert_eq!(decide(&proxy, &path), Decision::Allow(0), "{encoded}");
        proxy.rules.push(rule(&denied, RuleAction::Deny));
        for path in [
            &denied,
            &path,
            &format!("{path}/child"),
            &format!("{path}/%FF"),
        ] {
            assert_eq!(decide(&proxy, path), Decision::Deny(Some(1)), "{path}");
        }
        assert_eq!(
            decide(&proxy, &format!("{path}-public")),
            Decision::Allow(0)
        );
    }
}

#[test]
fn configured_deny_prefixes_require_literal_spelling() {
    let mut policy = EgressPolicy {
        http: Some(HttpProxy {
            port: 3128,
            rules: vec![rule("/files/private@tenant", RuleAction::Deny)],
            upstream_ca_pem: None,
        }),
        ..Default::default()
    };
    policy.validate().unwrap();
    policy.http.as_mut().unwrap().rules[0].path_prefix = "/files/private%40tenant".into();
    assert!(policy.validate().is_err());
}
