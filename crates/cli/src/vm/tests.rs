use clap::Parser;

#[test]
fn attachment_flags_select_typed_installation_policies() {
    use firemage_wire::{AssetDirectoryMode, AssetInstallPolicy, AssetRefreshPolicy};
    let parse = |flags: &[&str]| {
        let arguments = [
            "firemage",
            "vm",
            "attachment",
            "add",
            "worker",
            "code",
            "/opt/code",
        ];
        crate::args::Cli::try_parse_from(arguments.into_iter().chain(flags.iter().copied()))
    };
    for (flags, expected) in [
        (
            &[][..],
            (
                AssetRefreshPolicy::Cached,
                AssetInstallPolicy::EveryStart,
                AssetDirectoryMode::Replace,
            ),
        ),
        (
            &[
                "--refresh",
                "on-start",
                "--install",
                "every-start",
                "--directory-mode",
                "overlay",
            ][..],
            (
                AssetRefreshPolicy::OnStart,
                AssetInstallPolicy::EveryStart,
                AssetDirectoryMode::Overlay,
            ),
        ),
        (
            &["--refresh", "cached", "--install", "once"][..],
            (
                AssetRefreshPolicy::Cached,
                AssetInstallPolicy::Once,
                AssetDirectoryMode::Replace,
            ),
        ),
    ] {
        let cli = parse(flags).unwrap();
        let crate::args::Command::Resource(crate::args::Resource::Vm(super::Command::Attachment(
            super::attachment::Command::Add {
                refresh,
                install,
                directory_mode,
                ..
            },
        ))) = cli.command
        else {
            panic!("attachment add");
        };
        assert_eq!((refresh, install, directory_mode), expected);
    }
    assert!(parse(&["--refresh", "on-attach"]).is_err());
    assert!(parse(&["--install", "sometimes"]).is_err());
    assert!(parse(&["--directory-mode", "merge"]).is_err());
}

#[test]
fn spec_inputs_become_boot_files_and_flags_map_to_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let spec_path = dir.path().join("vm.toml");
    std::fs::write(&spec_path, "name = \"job\"\n").unwrap();
    let payload = dir.path().join("payload.bin");
    std::fs::write(&payload, b"data").unwrap();
    let spec = super::spec::spec(
        &spec_path,
        vec![
            format!("{}:run.sh", payload.display()),
            format!("{}:/opt/payload.bin", payload.display()),
        ],
    )
    .unwrap();
    assert_eq!(spec.files.len(), 2);
    assert_eq!(spec.files[0].path, "run.sh");
    assert_eq!(spec.files[1].path, "uploads/1");
    assert_eq!(
        spec.files[1].destination.as_deref(),
        Some("/opt/payload.bin")
    );
    assert!(super::spec::spec(&spec_path, vec!["no-colon".into()]).is_err());
    assert!(super::spec::spec(&spec_path, vec![format!("{}:../etc", payload.display())]).is_err());

    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "direct",
        "-d",
        "/tmp/x",
        "vm",
        "start",
        "00000000-0000-4000-8000-000000000000",
        "--output",
        "firemage/output/result",
        "--optional-output",
        "report.xml",
        "--env",
        "K=V",
    ])
    .unwrap();
    let crate::args::Command::Direct(direct) = cli.command else {
        panic!()
    };
    let crate::args::DirectCommand::Resource(crate::args::Resource::Vm(super::Command::Start {
        flags,
        overrides,
        ..
    })) = direct.command
    else {
        panic!()
    };
    let outputs = flags.outputs();
    assert_eq!(outputs.len(), 2);
    assert!(!outputs[0].optional && outputs[1].optional);
    assert!(overrides.build().unwrap().is_some());
    assert!(
        crate::args::Cli::try_parse_from(["firemage", "vm", "egress", "abc"]).is_err(),
        "vm egress needs a verb"
    );
    assert!(
        crate::args::Cli::try_parse_from(["firemage", "vm", "egress", "status", "abc"]).is_ok()
    );
}

/// The network filter flags map onto the route query, and an invalid verdict fails to build.
#[test]
fn network_filters_build_the_wire_filter_and_reject_bad_values() {
    use firemage_wire::{NetworkEventFilter, Verdict};
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "vm",
        "network",
        "export",
        "00000000-0000-4000-8000-000000000000",
        "--kind",
        "http,drop",
        "--protocol",
        "websocket",
        "--verdict",
        "denied",
        "--q",
        "example",
        "--port",
        "443",
        "--since",
        "10",
        "-o",
        "rows.jsonl",
    ])
    .unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Vm(super::Command::Network(
        super::network::Command::Export { filter, .. },
    ))) = cli.command
    else {
        panic!()
    };
    assert_eq!(
        filter.build(None, None, Some(1000)).unwrap(),
        NetworkEventFilter {
            kind: Some("http,drop".into()),
            protocol: Some(firemage_wire::NetworkProtocol::WebSocket),
            verdict: Some(Verdict::Denied),
            q: Some("example".into()),
            port: Some(443),
            since: Some(10),
            limit: Some(1000),
            ..Default::default()
        }
    );
    let bad = super::network::Filter {
        verdict: Some("maybe".into()),
        ..Default::default()
    };
    assert!(bad.build(None, None, None).is_err(), "strict verdict");
    let bad = super::network::Filter {
        protocol: Some("tcp".into()),
        ..Default::default()
    };
    assert!(bad.build(None, None, None).is_err(), "strict HTTP protocol");
    let bad = super::network::Filter::default();
    assert!(
        bad.clone().build(Some("../x".into()), None, None).is_err(),
        "run id is validated"
    );
    assert!(
        bad.build(None, None, Some(5000)).is_err(),
        "limit is capped"
    );
}

/// `--monitor` becomes a run override; `network traffic` refuses an inverted window.
#[test]
fn monitor_override_and_traffic_window() {
    use firemage_wire::MonitoringLevel;
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "vm",
        "start",
        "00000000-0000-4000-8000-000000000000",
        "--monitor",
        "pcap",
    ])
    .unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Vm(super::Command::Start {
        overrides,
        ..
    })) = cli.command
    else {
        panic!()
    };
    let monitoring = overrides.build().unwrap().unwrap().monitoring.unwrap();
    assert!(monitoring.network && monitoring.level == MonitoringLevel::Pcap);
    assert!(crate::overrides::monitoring("off").unwrap().is_off());
    assert!(crate::overrides::monitoring("full").is_err());
    assert!(
        crate::args::Cli::try_parse_from(["firemage", "vm", "start", "abc", "--monitor", "all"])
            .is_err(),
        "monitor values are closed"
    );
    assert!(crate::network::ensure_window(Some(5), Some(1)).is_err());
    assert!(crate::network::ensure_window(Some(-1), None).is_err());
    assert!(crate::network::ensure_window(None, Some(1)).is_ok());
}

#[test]
fn import_urls_never_replace_the_server_url() {
    // A positional URL once aliased the global --url and sent the token to that host.
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "--url",
        "https://server.example",
        "kernel",
        "import",
        "vmlinux",
        "https://downloads.example/vmlinux",
        "--alias",
        "linux",
    ])
    .unwrap();
    assert_eq!(cli.client.url.as_deref(), Some("https://server.example"));
    let crate::args::Command::Resource(crate::args::Resource::Kernel(
        crate::kernel::Command::Import { url, .. },
    )) = cli.command
    else {
        panic!()
    };
    assert_eq!(url, "https://downloads.example/vmlinux");
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "--url",
        "https://server.example",
        "upstream-proxy",
        "create",
        "--alias",
        "corp",
        "--endpoint",
        "http://proxy.example:3128",
    ])
    .unwrap();
    assert_eq!(cli.client.url.as_deref(), Some("https://server.example"));
}

#[test]
fn subcommand_usernames_never_replace_the_login_username() {
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "--username",
        "admin",
        "upstream-proxy",
        "create",
        "--alias",
        "corp",
        "--endpoint",
        "http://proxy.example:3128",
        "--proxy-username",
        "svc",
        "--password-secret",
        "s",
    ])
    .unwrap();
    assert_eq!(cli.client.username.as_deref(), Some("admin"));
    let cli = crate::args::Cli::try_parse_from(["firemage", "user", "create", "bob"]).unwrap();
    assert!(
        cli.client.username.is_none(),
        "a created user is not the login"
    );
    let cli = crate::args::Cli::try_parse_from([
        "firemage", "user", "update", "id", "--name", "bob", "--admin",
    ])
    .unwrap();
    assert!(cli.client.username.is_none());
    assert!(
        crate::args::Cli::try_parse_from([
            "firemage",
            "user",
            "update",
            "id",
            "--name",
            "bob",
            "--oidc-subject",
            "s",
            "--clear-oidc",
        ])
        .is_err(),
        "setting and clearing the OIDC subject at once is refused before the request"
    );
}

/// `vm start` follows a server VM with the same flags `vm create --start` has.
#[test]
fn vm_start_mirrors_the_create_wait_flags() {
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "vm",
        "start",
        "build",
        "--wait",
        "--timeout",
        "30",
        "--exit-code",
    ])
    .unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Vm(super::Command::Start {
        wait,
        timeout,
        exit_code,
        ..
    })) = cli.command
    else {
        panic!()
    };
    assert!(wait && exit_code);
    assert_eq!(timeout, 30);
    assert!(
        crate::args::Cli::try_parse_from(["firemage", "vm", "start", "build", "--exit-code"])
            .is_err(),
        "--exit-code needs --wait"
    );
}

#[test]
fn vm_logs_segment_and_full_are_exclusive_with_each_other_and_follow() {
    let cli =
        crate::args::Cli::try_parse_from(["firemage", "vm", "logs", "build", "--segment", "2"])
            .unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Vm(super::Command::Logs {
        segment,
        full,
        follow,
        ..
    })) = cli.command
    else {
        panic!()
    };
    assert_eq!((segment, full, follow), (Some(2), false, false));
    for args in [
        ["--segment", "1", "--full"],
        ["--segment", "1", "--follow"],
        ["--full", "--follow", "--run=latest"],
    ] {
        let argv = ["firemage", "vm", "logs", "build"]
            .into_iter()
            .chain(args)
            .collect::<Vec<_>>();
        assert!(crate::args::Cli::try_parse_from(argv).is_err(), "{args:?}");
    }
}

#[test]
fn network_update_names_the_network_and_its_new_name_separately() {
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "network",
        "update",
        "old",
        "--name",
        "new",
        "--subnet",
        "10.77.2.0/29",
        "--gateway",
        "10.77.2.1",
    ])
    .unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Network(
        crate::network::Command::Update { network, input },
    )) = cli.command
    else {
        panic!()
    };
    assert_eq!(network, "old");
    assert_eq!(input.clone().spec(Some("old")).unwrap().name, "new");
    let kept = crate::inputs::NetworkArgs {
        name: None,
        ..input
    };
    assert_eq!(kept.spec(Some("old")).unwrap().name, "old");
}

/// clap only checks argument ids and flag names for collisions in debug builds, so the
/// release CLI would misparse silently; this runs those checks over the whole tree.
#[test]
fn command_tree_has_no_argument_collisions() {
    use clap::CommandFactory;
    crate::args::Cli::command().debug_assert();
}

#[test]
fn monitoring_command_accepts_only_supported_levels() {
    for level in ["off", "metadata", "pcap"] {
        let cli =
            crate::args::Cli::try_parse_from(["firemage", "vm", "monitoring", "runner", level])
                .unwrap();
        let crate::args::Command::Resource(crate::args::Resource::Vm(super::Command::Monitoring {
            id,
            level: parsed,
        })) = cli.command
        else {
            panic!("monitoring command")
        };
        assert_eq!((id.as_str(), parsed.as_str()), ("runner", level));
    }
    assert!(
        crate::args::Cli::try_parse_from(["firemage", "vm", "monitoring", "runner", "full"])
            .is_err()
    );
}

#[test]
fn rebuild_flags_replace_the_oci_image_and_keep_registry_access() {
    use firemage_wire::Asset;
    let cli = crate::args::Cli::try_parse_from([
        "firemage",
        "vm",
        "rebuild",
        "agent",
        "--image",
        "example/agent:2",
        "--size-mib",
        "4096",
    ])
    .unwrap();
    let crate::args::Command::Resource(crate::args::Resource::Vm(super::Command::Rebuild {
        image,
        size_mib,
        ..
    })) = cli.command
    else {
        panic!("rebuild command")
    };
    let current: Asset = serde_json::from_value(serde_json::json!({
        "kind":"oci","image":"example/agent:1","size_mib":2048,"registry":{"ca_secret":"registry-ca"}
    }))
    .unwrap();
    let Some(Asset::Oci {
        image,
        size_mib,
        registry,
        ..
    }) = super::volume::rebuilt_rootfs(Some(&current), image, size_mib).unwrap()
    else {
        panic!("OCI rootfs")
    };
    assert_eq!((image.as_str(), size_mib), ("example/agent:2", 4096));
    assert!(registry.is_some());
    assert!(
        super::volume::rebuilt_rootfs(Some(&current), None, None)
            .unwrap()
            .is_none()
    );
    let local: Asset =
        serde_json::from_value(serde_json::json!({"kind":"local","path":"/images/root.ext4"}))
            .unwrap();
    assert!(super::volume::rebuilt_rootfs(Some(&local), None, Some(4096)).is_err());
    for command in [&["list", "agent"][..], &["delete", "agent", "cache"]] {
        let args = ["firemage", "vm", "volume"].iter().chain(command);
        assert!(
            crate::args::Cli::try_parse_from(args).is_ok(),
            "{command:?}"
        );
    }
}
