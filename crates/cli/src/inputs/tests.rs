use super::*;
use firemage_wire::{NetworkPolicy, RuleAction, SchemeMatch, ValueSource};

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
}

#[test]
fn rule_grammar_covers_actions_globs_ports_and_headers() {
    let args = PolicyArgs {
        alias: Some("RestrictedToOpenAI".into()),
        upstream_proxy: Some("FireMageCluster".into()),
        rules: vec![
            "GET,post https://llm.example/v1 Authorization=bearer:OpenAIKey".into(),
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
            file.policy.tunnels[0].target_port
        ),
        (15432, 5432)
    );
    assert_eq!(file.upstream_proxy.as_deref(), Some("FireMageCluster"));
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
}

#[test]
fn vm_flags_build_a_portable_document() {
    let args = VmArgs {
        name: Some("opencode-review".into()),
        image: Some("registry.example/agent:1".into()),
        size_mib: Some(8192),
        kernel: Some("vmlinux-6.1.155".into()),
        egress_policy: Some("RestrictedToOpenAI".into()),
        network: Some("ControlledNetwork".into()),
        address: Some("10.77.2.2".parse().unwrap()),
        mac: Some("02:fc:00:00:02:02".into()),
        attachments: vec!["AppBundle:/opt/review/AppBundle.tar.gz".into()],
        monitor: Some("pcap".into()),
        vcpus: Some(2),
        memory: Some(4096),
        command: Some(r#"["/bin/sh","/opt/review/run.sh"]"#.into()),
        ..Default::default()
    };
    let document: firemage_wire::VmConfigDocument =
        toml::from_str(&args.document().unwrap()).unwrap();
    assert_eq!(document.kernel_alias.as_deref(), Some("vmlinux-6.1.155"));
    assert_eq!(document.attachments[0].mode, 0o644);
    assert_eq!(document.vm.kind(), firemage_wire::VmKind::Job);
    assert!(document.vm.monitoring.is_pcap());
    assert_eq!(
        document.vm.workload.unwrap().command.unwrap()[1],
        "/opt/review/run.sh"
    );
    let bad = VmArgs {
        name: Some("x".into()),
        attachments: vec!["AppBundle:relative".into()],
        ..Default::default()
    };
    assert!(bad.document().is_err());
}
