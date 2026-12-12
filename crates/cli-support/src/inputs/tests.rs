use super::*;
use firemage_wire::{NetworkPolicy, RuleAction, SchemeMatch, ValueSource};

#[test]
fn websocket_rule_options_require_explicit_opt_in() {
    let parse = |rule: &str| {
        let file = PolicyArgs {
            alias: Some("events".into()),
            rules: vec![rule.into()],
            ..Default::default()
        }
        .file()?;
        file.policy.validate()?;
        anyhow::Ok(file.policy.http.unwrap().rules.remove(0))
    };
    assert!(
        parse("GET https://events.example/")
            .unwrap()
            .websocket
            .is_none()
    );
    assert!(
        parse("GET https://events.example/ websocket=false")
            .unwrap()
            .websocket
            .is_none()
    );
    let default = parse("GET https://events.example/ websocket=true").unwrap();
    assert_eq!(default.websocket.unwrap().idle_timeout_secs, 300);
    let custom = parse("GET https://events.example/ websocket-idle-timeout=600 websocket=true route=direct ips=10.0.0.0/8").unwrap();
    assert_eq!(custom.websocket.as_ref().unwrap().idle_timeout_secs, 600);
    let encoded = toml::to_string(&custom).unwrap();
    assert_eq!(
        toml::from_str::<firemage_wire::HttpRule>(&encoded).unwrap(),
        custom
    );
    for rule in [
        "GET https://events.example/ websocket=yes",
        "GET https://events.example/ websocket=true websocket=false",
        "GET https://events.example/ websocket-idle-timeout=600",
        "GET https://events.example/ websocket=false websocket-idle-timeout=600",
        "GET https://events.example/ websocket=true websocket-idle-timeout=9",
        "GET https://events.example/ websocket=true websocket-idle-timeout=86401",
        "GET https://events.example/ websocket=true websocket-idle-timeout=60 websocket-idle-timeout=60",
        "POST https://events.example/ websocket=true",
        "deny GET https://events.example/ websocket=true",
    ] {
        assert!(parse(rule).is_err(), "accepted {rule}");
    }
}

#[test]
fn network_flags_build_a_validated_spec() {
    let args = NetworkArgs {
        name: Some("ControlledNetwork".into()),
        subnet: Some("10.77.2.0/29".parse().unwrap()),
        gateway: Some("10.77.2.1".parse().unwrap()),
        policy: Some("firemage-only".into()),
        ..Default::default()
    };
    let spec = args.spec(None).unwrap();
    assert!(matches!(spec.policy, NetworkPolicy::FiremageOnly));
    let bad = NetworkArgs {
        name: Some("n".into()),
        subnet: Some("10.77.2.0/29".parse().unwrap()),
        gateway: Some("10.77.3.1".parse().unwrap()),
        ..Default::default()
    };
    assert!(bad.spec(None).is_err());
    let host_only = NetworkArgs {
        policy: Some("host-only".into()),
        ..NetworkArgs::default()
    };
    assert!(
        host_only.spec(Some("n")).is_err(),
        "host-only needs an address"
    );
    let both = NetworkArgs {
        file: Some("x.toml".into()),
        name: Some("n".into()),
        ..Default::default()
    };
    assert!(both.spec(None).is_err());
    let policy_with_file = NetworkArgs {
        file: Some("x.toml".into()),
        policy: Some("unrestricted".into()),
        ..Default::default()
    };
    assert!(policy_with_file.spec(None).is_err(), "--policy is a field");
}

/// `network update ID` without `--name` once renamed the network to its own id.
#[test]
fn network_update_never_takes_an_id_as_the_kept_name() {
    let args = NetworkArgs {
        subnet: Some("10.77.2.0/29".parse().unwrap()),
        gateway: Some("10.77.2.1".parse().unwrap()),
        ..Default::default()
    };
    assert_eq!(args.clone().spec(Some("build")).unwrap().name, "build");
    let error = args
        .spec(Some("00000000-0000-4000-8000-000000000000"))
        .unwrap_err();
    assert!(error.to_string().contains("--name is required"), "{error}");
}

#[test]
fn rule_grammar_covers_actions_globs_ports_and_headers() {
    let args = PolicyArgs {
        alias: Some("RestrictedToOpenAI".into()),
        rules: vec![
            "GET,post https://llm.example/v1 Authorization=bearer:OpenAIKey route=proxy:FireMageCluster".into(),
            "* any://*.docs.rs/".into(),
            "deny P* http://api.example:8080/admin".into(),
            "GET https://x.example/ X-Key=secret:Key:Token%20 ips=100.64.0.0/10,10.0.0.0/8".into(),
        ],
        tunnels: vec!["db:15432:db.example:5432".into()],
        http_port: 3128,
        ..Default::default()
    };
    let file = args.file().unwrap();
    let http = file.policy.http.unwrap();
    assert_eq!(http.port, 3128);
    let rules = &http.rules;
    assert_eq!(rules[0].methods, vec!["GET", "POST"]);
    assert_eq!(
        (
            rules[0].scheme,
            rules[0].port,
            rules[0].path_prefix.as_str()
        ),
        (SchemeMatch::Https, None, "/v1")
    );
    assert_eq!(
        rules[0].headers["Authorization"],
        ValueSource::Secret {
            secret: "OpenAIKey".into(),
            prefix: "Bearer ".into()
        }
    );
    assert!(
        rules[1].methods.is_empty()
            && rules[1].host == "*.docs.rs"
            && rules[1].scheme == SchemeMatch::Any
    );
    assert_eq!(
        (rules[2].action, rules[2].port, rules[2].methods.as_slice()),
        (RuleAction::Deny, Some(8080), &["P*".to_string()][..])
    );
    assert_eq!(
        rules[3].headers["X-Key"],
        ValueSource::Secret {
            secret: "Key".into(),
            prefix: "Token ".into()
        }
    );
    assert_eq!(rules[3].allowed_ips.len(), 2);
    assert!(rules[3].allowed_ips[0].contains(&"100.64.7.7".parse::<std::net::IpAddr>().unwrap()));
    assert_eq!(
        (
            file.policy.tunnels[0].listen_port,
            match file.policy.tunnels[0].destination {
                firemage_wire::TunnelDestination::Tcp { port, .. } => port,
                _ => panic!("TCP expected"),
            }
        ),
        (15432, 5432)
    );
    assert_eq!(
        rules[0].connection.as_ref().unwrap().route,
        firemage_wire::OutboundRoute::Proxy {
            proxy: "FireMageCluster".into()
        }
    );
    for bad in [
        "GET",
        "GET ftp://x/",
        "deny GET https://x/ H=bearer:k",
        "GET https://x/ H=plain",
        "GET https://x/ ips=nope",
    ] {
        let args = PolicyArgs {
            alias: Some("a".into()),
            rules: vec![bad.into()],
            ..Default::default()
        };
        assert!(args.file().is_err(), "{bad}");
    }
    let file_and_proxy = PolicyArgs {
        file: Some("p.toml".into()),
        rules: vec!["GET https://example.com/ route=proxy:corp".into()],
        ..Default::default()
    };
    assert!(file_and_proxy.file().is_err(), "--rule is a field");
}

#[test]
fn rule_grammar_scopes_clients_and_rewrites_hosts() {
    let parse = |rule: &str| {
        let file = PolicyArgs {
            alias: Some("agents".into()),
            rules: vec![rule.into()],
            ..Default::default()
        }
        .file()?;
        file.policy.validate()?;
        anyhow::Ok(file.policy.http.unwrap().rules.remove(0))
    };
    let scoped =
        parse("* https://claude.cli.example/ clients=claude,codex rewrite=cli.example").unwrap();
    assert_eq!(scoped.clients, ["claude", "codex"]);
    assert_eq!(scoped.rewrite_host.as_deref(), Some("cli.example"));
    let deny = parse("deny POST https://git.example/ clients=codex").unwrap();
    assert_eq!(
        (deny.action, deny.clients),
        (RuleAction::Deny, vec!["codex".into()])
    );
    assert!(
        parse("GET https://git.example/")
            .unwrap()
            .clients
            .is_empty()
    );
    for bad in [
        "GET https://x.example/ clients=Claude",
        "GET https://x.example/ clients=a clients=b",
        "GET https://*.example/ rewrite=x.example",
        "GET https://x.example/ rewrite=a.example rewrite=b.example",
        "deny GET https://x.example/ rewrite=y.example",
        "deny GET https://x.example/ clients=codex ips=10.0.0.0/8",
    ] {
        assert!(parse(bad).is_err(), "accepted {bad}");
    }
    let file: PolicyFile = toml::from_str(
        r#"
alias = "agents"
[[policy.http.rules]]
host = "claude.cli.example.com"
rewrite_host = "cli.example.com"
clients = ["claude"]
headers = { Authorization = { secret = "cli-token-claude", prefix = "Bearer " } }
"#,
    )
    .unwrap();
    file.policy.validate().unwrap();
    let rule = &file.policy.http.as_ref().unwrap().rules[0];
    assert_eq!(
        rule,
        &toml::from_str(&toml::to_string(rule).unwrap()).unwrap()
    );
}

/// A bare IPv6 literal is a host, `[v6]:PORT` splits at the bracket, `host:PORT` at the colon.
#[test]
fn rule_hosts_keep_ipv6_literals_intact() {
    let args = PolicyArgs {
        alias: Some("a".into()),
        rules: vec![
            "GET https://::1/".into(),
            "GET http://[fd00::2]:8080/api".into(),
            "GET http://10.0.0.1:81/".into(),
        ],
        ..Default::default()
    };
    let rules = args.file().unwrap().policy.http.unwrap().rules;
    assert_eq!((rules[0].host.as_str(), rules[0].port), ("::1", None));
    assert_eq!(
        (rules[1].host.as_str(), rules[1].port),
        ("fd00::2", Some(8080))
    );
    assert_eq!(
        (rules[2].host.as_str(), rules[2].port),
        ("10.0.0.1", Some(81))
    );
}

/// Every field flag conflicts with `--file`, and `--env` keys must not be empty.
#[test]
fn vm_field_flags_are_exclusive_with_a_file() {
    let file_and_image = VmArgs {
        file: Some("spec.toml".into()),
        image: Some("registry.example/agent:1".into()),
        ..Default::default()
    };
    assert!(file_and_image.is_by_fields());
    assert!(file_and_image.document().is_err());
    let nameless = VmArgs {
        image: Some("registry.example/agent:1".into()),
        ..Default::default()
    };
    assert!(
        nameless
            .document()
            .unwrap_err()
            .to_string()
            .contains("--name is required")
    );
    let empty_key = VmArgs {
        name: Some("x".into()),
        environment: vec!["=v".into()],
        ..Default::default()
    };
    assert!(empty_key.document().is_err());
    assert!(!VmArgs::default().is_by_fields());
}

#[test]
fn rule_timeout_word_sets_the_upstream_budget() {
    let args = PolicyArgs {
        alias: Some("a".into()),
        rules: vec![
            "GET,POST https://llm.example/v1 Authorization=bearer:OpenAIKey timeout=600".into(),
            "GET any://docs.rs/".into(),
        ],
        ..Default::default()
    };
    let rules = args.file().unwrap().policy.http.unwrap().rules;
    assert_eq!(rules[0].timeout_secs, Some(600));
    assert!(rules[0].headers.contains_key("Authorization"));
    assert!(rules[1].timeout_secs.is_none());
    for bad in [
        "GET https://x/ timeout=abc",
        "GET https://x/ timeout=0",
        "GET https://x/ timeout=3601",
        "GET https://x/ timeout=5 timeout=6",
        "deny GET https://x/ timeout=5",
    ] {
        let args = PolicyArgs {
            alias: Some("a".into()),
            rules: vec![bad.into()],
            ..Default::default()
        };
        assert!(args.file().is_err(), "{bad}");
    }
}

#[test]
fn vm_flags_build_a_portable_document() {
    let args = VmArgs {
        name: Some("opencode-review".into()),
        description: Some("Reviews pull requests".into()),
        image: Some("registry.example/agent:1".into()),
        size_mib: Some(8192),
        kernel: Some("vmlinux-6.1.155".into()),
        egress_policy: vec!["RestrictedToOpenAI".into()],
        network: Some("ControlledNetwork".into()),
        address: Some("10.77.2.2".parse().unwrap()),
        mac: Some("02:fc:00:00:02:02".into()),
        attachments: vec!["AppBundle:/opt/review/AppBundle.tar.gz".into()],
        services: vec!["web:app".into()],
        monitor: Some("pcap".into()),
        vcpus: Some(2),
        memory: Some(4096),
        command: Some(r#"["/bin/sh","/opt/review/run.sh"]"#.into()),
        keep_latest: Some(5),
        ..Default::default()
    };
    let document: firemage_wire::VmConfigDocument =
        toml::from_str(&args.document().unwrap()).unwrap();
    assert_eq!(document.vm.keep_latest, Some(5));
    assert_eq!(
        document.vm.description.as_deref(),
        Some("Reviews pull requests")
    );
    assert_eq!(document.kernel_alias.as_deref(), Some("vmlinux-6.1.155"));
    assert_eq!(document.attachments[0].mode, 0o644);
    assert_eq!(document.services[0].name, "web");
    assert_eq!(document.services[0].route, "app");
    assert_eq!(document.vm.kind(), firemage_wire::VmKind::Job);
    assert!(document.vm.monitoring.is_pcap());
    assert_eq!(
        document.vm.workload.unwrap().command.unwrap()[1],
        "/opt/review/run.sh"
    );
    let assigned = VmArgs {
        name: Some("x".into()),
        network: Some("ControlledNetwork".into()),
        ..Default::default()
    };
    let document: firemage_wire::VmConfigDocument =
        toml::from_str(&assigned.document().unwrap()).unwrap();
    let network = document.vm.network.unwrap();
    assert!(network.mac.is_none() && network.address.is_none() && network.address6.is_none());
    let bad = VmArgs {
        name: Some("x".into()),
        attachments: vec!["AppBundle:relative".into()],
        ..Default::default()
    };
    assert!(bad.document().is_err());
}

#[test]
fn rules_and_tunnels_select_independent_routes_and_dns() {
    use firemage_wire::{DestinationDns, OutboundRoute};
    let id = "00000000-0000-4000-8000-000000000001";
    let file = PolicyArgs {
        alias: Some("mixed".into()),
        rules: vec![
            "GET https://packages.example/ route=proxy:package%20cache dns=proxy".into(),
            "GET http://private.example/ route=direct ips=10.0.0.0/8".into(),
            "GET https://default.example/".into(),
            "deny * any://blocked.example/".into(),
        ],
        tunnels: vec![format!(
            "db:15432:db.example:5432 route=proxy-id:{id} dns=server ips=10.0.0.0/8"
        )],
        ..Default::default()
    }
    .file()
    .unwrap();
    let rules = &file.policy.http.as_ref().unwrap().rules;
    assert_eq!(
        rules[0].connection.as_ref().unwrap().route,
        OutboundRoute::Proxy {
            proxy: "package cache".into()
        }
    );
    assert_eq!(
        rules[0].connection.as_ref().unwrap().dns,
        Some(DestinationDns::Proxy)
    );
    assert_eq!(
        rules[1].connection.as_ref().unwrap().route,
        OutboundRoute::Direct
    );
    assert_eq!(
        rules[1].allowed_ips,
        vec!["10.0.0.0/8".parse::<ipnet::IpNet>().unwrap()]
    );
    assert_eq!(
        rules[2].connection.as_ref().unwrap().route,
        OutboundRoute::Direct
    );
    assert!(rules[3].connection.is_none());
    assert!(rules.iter().all(|rule| rule.upstream.is_none()));
    assert_eq!(
        file.policy.tunnels[0].connection.as_ref().unwrap().route,
        OutboundRoute::Proxy { proxy: id.into() }
    );
    assert_eq!(file.policy.tunnels[0].allowed_ips.len(), 1);
    for rule in [
        "GET https://x/ upstream=direct",
        "GET https://x/ route=default",
        "GET https://x/ route=direct dns=proxy",
        "GET https://x/ dns=invalid",
        "GET https://x/ dns=server dns=server",
        "GET https://x/ route=",
        "GET https://x/ route=proxy:",
        "GET https://x/ route=proxy-id:bad",
        "GET https://x/ route=direct route=default",
        "deny GET https://x/ route=default",
    ] {
        assert!(
            PolicyArgs {
                alias: Some("p".into()),
                rules: vec![rule.into()],
                ..Default::default()
            }
            .file()
            .is_err(),
            "{rule}"
        );
    }
    for tunnel in [
        "db:15432:db.example:5432 route=direct route=default",
        "db:15432:db.example:5432 unknown=value",
    ] {
        assert!(
            PolicyArgs {
                alias: Some("p".into()),
                tunnels: vec![tunnel.into()],
                ..Default::default()
            }
            .file()
            .is_err(),
            "{tunnel}"
        );
    }
}

#[test]
fn unix_tunnel_cli_does_not_change_the_tcp_unix_hostname() {
    let input = policy::PolicyArgs {
        alias: Some("test".into()),
        tunnels: vec![
            "device:27015:unix://1234".into(),
            "tcp:27016:unix:1234".into(),
        ],
        ..Default::default()
    }
    .file()
    .unwrap();
    assert_eq!(
        input.policy.tunnels[0].destination,
        firemage_wire::TunnelDestination::Unix {
            grant: "1234".into()
        }
    );
    assert_eq!(
        input.policy.tunnels[1].destination,
        firemage_wire::TunnelDestination::Tcp {
            host: "unix".into(),
            port: 1234
        }
    );
}

#[test]
fn ipv6_flags_and_bracketed_tunnel_preserve_family() {
    let network = NetworkArgs {
        name: Some("v6".into()),
        subnet6: Some("fd77::/64".parse().unwrap()),
        gateway6: Some("fd77::1".parse().unwrap()),
        ..Default::default()
    }
    .spec(None)
    .unwrap();
    assert!(network.gateway.is_none());
    assert_eq!(network.gateway6.unwrap().to_string(), "fd77::1");
    let make = |target: &str| {
        policy::PolicyArgs {
            alias: Some("v6".into()),
            tunnels: vec![target.into()],
            ..Default::default()
        }
        .file()
    };
    let tunnel = make("origin:18080:[fd77::9]:8080 ips=fd77::/64").unwrap();
    assert_eq!(
        tunnel.policy.tunnels[0].destination,
        firemage_wire::TunnelDestination::Tcp {
            host: "fd77::9".into(),
            port: 8080
        }
    );
    assert!(make("origin:18080:fd77::9:8080").is_err());
    assert!(make("origin:18080:[fe80::1%eth0]:8080").is_err());
}
