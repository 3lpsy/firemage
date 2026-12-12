use super::spec::{Form, to_toml};
use serde_json::{Value, json};
fn form() -> Form {
    Form {
        name: "runner".into(),
        description: String::new(),
        mode: "managed".into(),
        isolation: "jailed".into(),
        socket: String::new(),
        kernel: "vmlinux".into(),
        source: "local".into(),
        rootfs: "/assets/root.ext4".into(),
        connection: Some(firemage_wire::OutboundConnection::direct()),
        rootfs_sha: String::new(),
        rootfs_size: "2048".into(),
        kind: "job".into(),
        keep_latest: String::new(),
        command: String::new(),
        terminal: false,
        web_terminal: false,
        shell_command: String::new(),
        shell_sessions: Default::default(),
        metadata: String::new(),
        registry: Default::default(),
        vcpus: "2".into(),
        memory: "512".into(),
        network: String::new(),
        address: String::new(),
        address6: String::new(),
        mac: "06:00:00:00:00:02".into(),
        monitoring: "off".into(),
        userdata: String::new(),
        userdata_asset: String::new(),
        userdata_asset_refresh: Default::default(),
        userdata_from_asset: false,
        boot_args: "console=ttyS0".into(),
    }
}
#[test]
fn monitoring_round_trips_through_the_spec_and_is_absent_when_off() {
    let mut input = form();
    input.network = "isolated".into();
    input.address = "10.77.0.2".into();
    input.monitoring = "pcap".into();
    let spec = input.spec().unwrap();
    assert_eq!(
        spec["monitoring"],
        json!({"network": true, "level": "pcap"})
    );
    let restored: firemage_wire::VmSpec = serde_json::from_value(spec.clone()).unwrap();
    assert!(restored.monitoring.is_pcap());
    let mut off = form();
    off.network = "isolated".into();
    off.address = "10.77.0.2".into();
    let cleared = super::merge::merge_guided(&spec, off.spec().unwrap());
    assert!(cleared.get("monitoring").is_none());
    assert!(form().spec().unwrap().get("monitoring").is_none());
    let mut assigned = form();
    assigned.network = "isolated".into();
    assigned.mac.clear();
    assert!(assigned.spec().unwrap()["network"].get("mac").is_none());
    let mut invalid = form();
    invalid.network = "isolated".into();
    invalid.monitoring = "full".into();
    assert!(invalid.spec().is_err());
}

#[test]
fn guided_ipv6_and_dual_stack_keep_each_address_through_toml() {
    let mut input = form();
    input.network = "ipv6".into();
    input.address6 = "fd30::2".into();
    let ipv6 = input.spec().unwrap();
    assert!(ipv6["network"].get("address").is_none());
    assert_eq!(ipv6["network"]["address6"], "fd30::2");
    let parsed: firemage_wire::VmSpec = toml::from_str(&to_toml(&ipv6).unwrap()).unwrap();
    assert!(parsed.network.as_ref().unwrap().address.is_none());
    assert_eq!(
        parsed
            .network
            .as_ref()
            .unwrap()
            .address6
            .unwrap()
            .to_string(),
        "fd30::2"
    );
    let mut input = form();
    input.network = "dual".into();
    input.address = "172.30.0.2".into();
    input.address6 = "fd30::2".into();
    let dual = input.spec().unwrap();
    assert_eq!(dual["network"]["address"], "172.30.0.2");
    assert_eq!(dual["network"]["address6"], "fd30::2");
}
#[test]
fn guided_offline_definition_omits_network_and_preserves_resources() {
    let spec = form().spec().unwrap();
    assert!(spec.get("network").is_none());
    assert_eq!(spec["vcpus"], 2);
    assert_eq!(spec["memory_mib"], 512);
    assert_eq!(
        spec["kernel"],
        json!({ "kind" : "kernel", "name" : "vmlinux" })
    );
}
#[test]
fn catalog_kernel_and_oci_reference_are_preserved() {
    let mut input = form();
    input.source = "oci".into();
    input.rootfs = format!("example.test/runner@sha256:{}", "a".repeat(64));
    let spec = input.spec().unwrap();
    assert_eq!(spec["kernel"]["name"], "vmlinux");
    assert_eq!(spec["rootfs"]["kind"], "oci");
    assert_eq!(
        spec["rootfs"]["image"],
        format!("example.test/runner@sha256:{}", "a".repeat(64))
    );
}
#[test]
fn full_toml_preserves_nested_assets_and_skips_absent_options() {
    let mut original = form().spec().unwrap();
    original["metadata"] = Value::Null;
    original["initrd"] = Value::Null;
    original["files"] = json!(
        [{ "path" : "input", "content" : "hello", "encoding" : "utf8" }]
    );
    let text = to_toml(&original).unwrap();
    let decoded: Value = toml::from_str(&text).unwrap();
    assert_eq!(decoded["kernel"], original["kernel"]);
    assert_eq!(decoded["files"], original["files"]);
    assert!(decoded.get("metadata").is_none());
}

#[test]
fn full_toml_rejects_unrepresentable_metadata_without_changing_the_draft() {
    for metadata in [
        json!({"optional": null, "job": "review"}),
        json!({"nested": {"optional": null}}),
        json!({"values": ["review", null]}),
    ] {
        let mut input = form();
        input.metadata = metadata.to_string();
        let original = input.draft().unwrap();
        let before = original.clone();
        let error = to_toml(&original).unwrap_err();
        assert!(error.contains("Metadata contains values TOML cannot represent"));
        assert!(error.contains("Guided setup"));
        assert_eq!(original["metadata"], metadata);
        assert_eq!(original, before);
    }
}

#[test]
fn full_toml_preserves_representable_json_metadata() {
    let mut input = form();
    let metadata =
        json!({"job":"review", "options":{"enabled":false,"attempts":0}, "files":["a", "b"]});
    input.metadata = metadata.to_string();
    let text = to_toml(&input.draft().unwrap()).unwrap();
    let restored: Value = toml::from_str(&text).unwrap();
    assert_eq!(restored["metadata"], metadata);
}
#[test]
fn guided_resources_reject_invalid_capacity() {
    let mut input = form();
    input.vcpus = "0".into();
    assert!(input.spec().is_err());
    let mut input = form();
    input.memory = "63".into();
    assert!(input.spec().is_err());
}

#[test]
fn guided_modes_make_host_privileges_explicit() {
    assert_eq!(form().spec().unwrap()["security"]["mode"], "jailed");
    let mut trusted = form();
    trusted.isolation = "trusted".into();
    assert_eq!(trusted.spec().unwrap()["security"]["mode"], "trusted");
    let mut external = form();
    external.mode = "socket".into();
    external.socket = "/run/vm.sock".into();
    assert_eq!(external.spec().unwrap()["security"]["mode"], "external");
    let mut invalid = form();
    invalid.isolation = "external".into();
    assert!(invalid.spec().is_err());
}

#[test]
fn registry_credentials_preserve_references_through_toml_editing() {
    for auth in [
        json!({"kind":"basic", "username":"robot-build", "password_secret":"registry-password"}),
        json!({"kind":"bearer", "token_secret":"registry-token"}),
    ] {
        let registry = json!({"auth":auth, "token_realm":"https://auth.example.com/token", "ca_secret":"registry-ca"});
        let mut input = form();
        input.source = "oci".into();
        input.rootfs = format!("registry.example.com/job@sha256:{}", "a".repeat(64));
        input.registry = super::registry::RegistryForm::from_value(&registry);
        let spec = input.spec().unwrap();
        assert_eq!(spec["rootfs"]["registry"], registry);
        let mut edited: Value = toml::from_str(&to_toml(&spec).unwrap()).unwrap();
        edited["memory_mib"] = json!(1024);
        assert_eq!(edited["rootfs"]["registry"], registry);
    }
}

#[test]
fn registry_modes_omit_inactive_credentials_and_allow_anonymous_custom_ca() {
    let mut registry = super::registry::RegistryForm::default();
    assert!(registry.value().unwrap().is_none());
    registry.ca_secret = "registry-ca".into();
    registry.password_secret = "stale-credential".into();
    assert_eq!(
        registry.value().unwrap().unwrap(),
        json!({"ca_secret":"registry-ca"})
    );
    registry.mode = "bearer".into();
    assert!(
        registry
            .value()
            .unwrap_err()
            .contains("Registry bearer token")
    );
    registry.token_secret = "invalid secret".into();
    assert!(registry.value().is_err());
    registry.token_secret = "token".into();
    registry.token_realm = "http://auth.example.com/token".into();
    assert!(registry.value().unwrap_err().contains("HTTPS"));
    registry.token_realm.clear();
    assert!(
        registry.value().unwrap().unwrap()["auth"]
            .get("password_secret")
            .is_none()
    );
    registry.mode = "basic".into();
    registry.username = "bad:user".into();
    assert!(registry.value().unwrap_err().contains("username"));
}

#[test]
fn guided_oci_accepts_tags_and_checks_explicit_digests() {
    for image in ["alpine:latest", "registry.example.com/job:stable", "alpine"] {
        let mut input = form();
        input.source = "oci".into();
        input.rootfs = image.into();
        assert_eq!(input.spec().unwrap()["rootfs"]["image"], image);
    }
    for image in [
        "alpine@sha256:abc".into(),
        format!("alpine@sha256:{}", "A".repeat(64)),
        "https://example.com/image".into(),
    ] {
        let mut input = form();
        input.source = "oci".into();
        input.rootfs = image;
        assert!(input.spec().is_err());
    }
}

#[test]
fn guided_kernel_requires_catalog_selection() {
    for kernel in ["", "/outside/vmlinux", "https://example.com/vmlinux"] {
        let mut input = form();
        input.kernel = kernel.into();
        assert!(input.spec().is_err());
    }
}

#[test]
fn guided_edits_preserve_hidden_settings_and_remove_cleared_fields() {
    let mut base = form().spec().unwrap();
    base["attachments"] = json!([{"asset_id":"00000000-0000-0000-0000-000000000001", "destination":"/workspace/config", "mode":420}]);
    base["files"] = json!([{"path":"input", "content":"keep"}]);
    base["environment"] = json!({"TOKEN":{"kind":"secret","secret":"api-key"}});
    base["security"]["pids_max"] = json!(123);
    base["drives"] = json!([{"id":"data","asset":{"kind":"local","path":"/assets/data.ext4"},"read_only":false}]);
    base["rootfs"] = json!({"kind":"oci", "image":"alpine:3.22", "size_mib":4096,"registry":{"ca_secret":"registry-ca"}});
    base["userdata"] = json!("old script");
    base["network"] = json!({"network":"old"});
    let mut input = form();
    input.source = "oci".into();
    input.rootfs = "alpine:3.22".into();
    input.registry = super::registry::RegistryForm::from_value(&base["rootfs"]["registry"]);
    input.connection = serde_json::from_value(base["rootfs"]["connection"].clone()).ok();
    input.memory = "1024".into();
    input.rootfs_size = "4096".into();
    let updated = super::merge::merge_guided(&base, input.spec().unwrap());
    for key in [
        "attachments",
        "files",
        "environment",
        "drives",
        "security",
        "rootfs",
    ] {
        assert_eq!(updated[key], base[key], "lost {key}");
    }
    assert_eq!(updated["memory_mib"], 1024);
    assert!(updated.get("network").is_none());
    assert!(updated.get("userdata").is_none());
}
#[test]
fn toml_draft_preserves_incomplete_guided_inputs() {
    let mut input = form();
    input.kernel.clear();
    input.rootfs.clear();
    input.memory = "invalid".into();
    let draft = input.draft().unwrap();
    assert_eq!(draft["memory_mib"], "invalid");
    assert_eq!(draft["kernel"]["name"], "");
    assert!(to_toml(&draft).is_ok());
}

#[test]
fn unchanged_toml_returns_to_the_original_invalid_guided_input() {
    let mut input = form();
    input.source = "oci".into();
    input.rootfs = "alpine:latest".into();
    input.command = "asdfasdf".into();
    let generated = to_toml(&input.draft().unwrap()).unwrap();
    assert!(super::tabs::parse(&generated).is_err());
    assert_eq!(
        super::tabs::guided_value(&generated, &generated).unwrap(),
        None,
        "returning to Guided setup must retain the raw invalid command"
    );
}

#[test]
fn changed_toml_only_replaces_guided_fields_when_it_parses() {
    let original = form().spec().unwrap();
    let generated = to_toml(&original).unwrap();
    for invalid in [
        format!("{generated}\n["),
        generated.replace("memory_mib = 512", "memory_mib = \"unfinished\""),
    ] {
        assert!(super::tabs::guided_value(&invalid, &generated).is_err());
    }
    let corrected = generated.replace("memory_mib = 512", "memory_mib = 1024");
    let guided = super::tabs::guided_value(&corrected, &generated)
        .unwrap()
        .unwrap();
    assert_eq!(guided["memory_mib"], 1024);
    assert_eq!(guided["kernel"], original["kernel"]);
}

#[test]
fn guided_external_edits_preserve_boot_sources() {
    let mut base = form().spec().unwrap();
    base["socket"] = json!("/run/external.sock");
    base["security"]["mode"] = json!("external");
    let mut input = form();
    input.mode = "socket".into();
    input.socket = "/run/external.sock".into();
    let updated = super::merge::merge_guided(&base, input.spec().unwrap());
    assert_eq!(updated["kernel"], base["kernel"]);
    assert_eq!(updated["rootfs"], base["rootfs"]);
}

#[test]
fn complete_guided_definition_preserves_all_sections_through_toml() {
    let mut input = form();
    input.source = "oci".into();
    input.rootfs = "alpine:latest".into();
    input.rootfs_size = "8192".into();
    input.kind = "persistent".into();
    input.command = r#"["/bin/sh", "-lc", "printf '%s\\n' 'hello world'"]"#.into();
    input.terminal = true;
    input.network = "isolated".into();
    input.address = "10.77.0.2".into();
    input.metadata = r#"{"job":"review"}"#.into();
    input.userdata = "echo setup".into();
    let base = json!({
        "environment":{"MODEL_KEY":{"secret":"api-key"}},
        "files":[{"path":"instructions","content":"review this","encoding":"utf8","mode":420}],
        "attachments":[{"asset_id":"00000000-0000-0000-0000-000000000001","destination":"/workspace/source.tar","mode":420}],
        "secret_attachments":[{"secret":"config","destination":"/etc/reviewer/config","mode":384}],
        "initrd":{"kind":"local","path":"/assets/initrd"},
        "drives":[{"id":"data","asset":{"kind":"local","path":"/assets/data"},"read_only":true}],
        "security":{"mode":"jailed","pids_max":200}
    });
    let value = super::merge::merge_guided(&base, input.spec().unwrap());
    let validated = super::draft::validate(value, &Value::Null).unwrap();
    let restored: firemage_wire::VmSpec = toml::from_str(&to_toml(&validated).unwrap()).unwrap();
    assert!(restored.terminal);
    assert_eq!(restored.metadata.unwrap()["job"], "review");
    assert_eq!(
        restored.workload.unwrap().command.unwrap()[2],
        "printf '%s\\n' 'hello world'"
    );
    assert_eq!(validated["rootfs"]["size_mib"], 8192);
    assert_eq!(validated["environment"], base["environment"]);
    assert_eq!(validated["files"][0]["content"], "review this");
    assert_eq!(
        validated["attachments"][0]["destination"],
        "/workspace/source.tar"
    );
    assert_eq!(validated["secret_attachments"][0]["secret"], "config");
    assert_eq!(validated["initrd"]["path"], "/assets/initrd");
    assert_eq!(validated["drives"][0]["read_only"], true);
    assert_eq!(restored.security.pids_max, 200);
}

#[test]
fn workload_and_metadata_validate_before_saving_and_source_changes_clear_workload() {
    for command in ["not JSON", "{}", "[]", "[1]", r#"[""]"#] {
        let mut input = form();
        input.source = "oci".into();
        input.rootfs = "alpine".into();
        input.command = command.into();
        assert!(input.spec().is_err(), "accepted {command}");
    }
    let mut input = form();
    input.metadata = "invalid JSON".into();
    assert!(input.spec().is_err());
    let base = json!({"kind":"persistent","workload":{"command":["sh"]}});
    let changed = super::merge::merge_guided(&base, form().spec().unwrap());
    assert!(changed.get("workload").is_none());
    assert_eq!(changed["kind"], "job");
    let mut invalid = form();
    invalid.kind = "sometimes".into();
    assert!(invalid.spec().is_err());
    // Without an explicit type the image source decides: OCI is a Job, a local disk Persistent.
    let mut implied = form();
    implied.kind = String::new();
    assert_eq!(implied.spec().unwrap()["kind"], "persistent");
    let mut implied = form();
    implied.kind = String::new();
    implied.source = "oci".into();
    implied.rootfs = "alpine".into();
    assert_eq!(implied.spec().unwrap()["kind"], "job");
}

#[test]
fn edit_validation_preserves_immutable_runtime_and_isolation() {
    let original = super::draft::validate(form().spec().unwrap(), &Value::Null).unwrap();
    let mut changed = original.clone();
    changed["security"]["mode"] = json!("trusted");
    assert!(
        super::draft::validate(changed, &original)
            .unwrap_err()
            .contains("fixed at creation")
    );
    let mut changed = original.clone();
    changed["memory_mib"] = json!(1024);
    super::draft::validate(changed, &original).unwrap();
}

/// New VM names follow the alias rule; an edit may keep the stored name.
#[test]
fn vm_names_follow_the_rule_unless_kept() {
    let mut legacy = form();
    legacy.name = "build_runner".into();
    let spec = legacy.spec().unwrap();
    let error = super::draft::validate(spec.clone(), &Value::Null).unwrap_err();
    assert!(error.starts_with("VM name must be"), "{error}");
    super::draft::validate(spec.clone(), &spec).unwrap();
}

#[test]
fn web_terminal_defaults_validates_and_survives_guided_toml() {
    let mut input = form();
    input.web_terminal = true;
    let value = input.spec().unwrap();
    let restored: Value = toml::from_str(&to_toml(&value).unwrap()).unwrap();
    assert_eq!(
        restored["web_terminal"]["command"],
        json!(["/bin/sh", "-i"])
    );
    let disabled = super::merge::merge_guided(&value, form().spec().unwrap());
    assert!(disabled.get("web_terminal").is_none());
    // S9: limits set in TOML or through the CLI survive a guided save. The form loads and owns
    // the default user and sessions, and TOML keeps the sessions table.
    let mut limited = value.clone();
    limited["web_terminal"]["max_sessions"] = json!(4);
    limited["web_terminal"]["scrollback_kib"] = json!(1024);
    limited["web_terminal"]["user"] = json!("agent");
    limited["web_terminal"]["sessions"] = json!({"claude":{"command":["/bin/claude"]}});
    let bash = |sessions: firemage_webui_component_web_shell::TerminalForm| {
        let mut input = form();
        input.web_terminal = true;
        input.shell_command = r#"["/bin/bash","-l"]"#.into();
        input.shell_sessions = sessions;
        input.spec()
    };
    let loaded = firemage_webui_component_web_shell::TerminalForm::from_spec(&limited);
    let saved = super::merge::merge_guided(&limited, bash(loaded).unwrap());
    assert_eq!(
        saved["web_terminal"],
        json!({"command":["/bin/bash","-l"],"max_sessions":4,"scrollback_kib":1024,
            "user":"agent","sessions":{"claude":{"command":["/bin/claude"]}}})
    );
    let restored: Value = toml::from_str(&to_toml(&saved).unwrap()).unwrap();
    assert_eq!(restored["web_terminal"], saved["web_terminal"]);
    let cleared = super::merge::merge_guided(&saved, bash(Default::default()).unwrap());
    assert_eq!(
        cleared["web_terminal"],
        json!({"command":["/bin/bash","-l"],"max_sessions":4,"scrollback_kib":1024})
    );
    // The spec validation also checks the sessions, here a relative program.
    let relative = firemage_webui_component_web_shell::TerminalForm {
        user: String::new(),
        sessions: vec![firemage_webui_component_web_shell::SessionRow {
            name: "claude".into(),
            command: r#"["claude"]"#.into(),
            user: String::new(),
        }],
    };
    let error = bash(relative).unwrap_err();
    assert!(error.contains("web_terminal.sessions.claude"), "{error}");
    for command in ["[]", "[1]", "[\"sh\"]", "invalid"] {
        let mut input = form();
        input.web_terminal = true;
        input.shell_command = command.into();
        assert!(input.spec().is_err(), "accepted {command}");
    }
    let mut external = form();
    external.mode = "socket".into();
    external.web_terminal = true;
    assert!(external.spec().is_err());
}

#[test]
fn machine_summary_uses_display_labels() {
    use super::guided::machine_summary;
    assert_eq!(
        machine_summary("", "oci", "managed", "jailed"),
        "Job · Managed · Jailed"
    );
    assert_eq!(
        machine_summary("persistent", "local", "managed", "trusted"),
        "Persistent · Managed · Trusted"
    );
    assert_eq!(
        machine_summary("persistent", "local", "socket", "external"),
        "Persistent · Socket · External"
    );
}

#[test]
fn guided_edits_preserve_mounts_and_their_init_contract() {
    let base = json!({"name":"runner","mount_init":"managed-v1","mounts":[{
        "mount_id":"12345678-1234-1234-1234-123456789012","guest_path":"/workspace",
        "direction":"host-to-vm","permissions":{"uid":1000,"gid":1000,"file_mode":416,"directory_mode":488,"xattrs":["user.comment"]}
    }]});
    let merged = super::merge::merge_guided(&base, form().spec().unwrap());
    assert_eq!(merged["mounts"], base["mounts"]);
    assert_eq!(merged["mount_init"], base["mount_init"]);
    let text = to_toml(&merged).unwrap();
    let restored: firemage_wire::VmSpec = toml::from_str(&text).unwrap();
    assert_eq!(restored.mounts[0].permissions.file_mode, 0o640);
    assert_eq!(restored.mounts[0].permissions.xattrs, vec!["user.comment"]);
}

// The guided form edits only the workload command; `tty` settings from TOML survive a save.
#[test]
fn guided_save_keeps_workload_tty_settings() {
    let base =
        json!({"name":"agent","workload":{"command":["/bin/old"],"tty":true,"tty_serial":false}});
    let oci = |command: &str| {
        let mut input = form();
        input.source = "oci".into();
        input.rootfs = "alpine:latest".into();
        input.rootfs_size = "2048".into();
        input.command = command.into();
        input.spec().unwrap()
    };
    let updated = super::merge::merge_guided(&base, oci(r#"["/usr/bin/agent"]"#));
    assert_eq!(
        updated["workload"],
        json!({"command":["/usr/bin/agent"],"tty":true,"tty_serial":false})
    );
    let cleared = super::merge::merge_guided(&base, oci(""));
    assert_eq!(cleared["workload"], json!({"tty":true,"tty_serial":false}));
    let plain = super::merge::merge_guided(&json!({"workload":{"command":["/bin/old"]}}), oci(""));
    assert!(plain.get("workload").is_none());
}
#[test]
fn keep_latest_is_a_job_setting_and_blank_clears_it() {
    let mut input = form();
    input.keep_latest = " 3 ".into();
    let kept = input.spec().unwrap();
    assert_eq!(kept["keep_latest"], 3);
    for invalid in ["0", "1001", "x"] {
        let mut input = form();
        input.keep_latest = invalid.into();
        let error = input.spec().unwrap_err();
        assert!(error.contains("Keep latest runs"), "{invalid}: {error}");
    }
    let mut persistent = form();
    persistent.kind = "persistent".into();
    persistent.keep_latest = "3".into();
    assert!(persistent.spec().unwrap().get("keep_latest").is_none());
    let cleared = super::merge::merge_guided(&kept, form().spec().unwrap());
    assert!(cleared.get("keep_latest").is_none());
}

#[test]
fn userdata_source_switches_replace_the_other_field() {
    let asset = "00000000-0000-4000-8000-000000000001";
    let base = json!({"userdata": "echo inline", "files": []});
    let mut input = form();
    input.userdata = "echo kept for switching back".into();
    input.userdata_from_asset = true;
    assert!(input.spec().is_err(), "an asset source needs an asset");
    let mut input = form();
    input.userdata_from_asset = true;
    input.userdata_asset = asset.into();
    input.userdata_asset_refresh = firemage_wire::AssetRefreshPolicy::OnStart;
    let updated = super::merge::merge_guided(&base, input.spec().unwrap());
    assert_eq!(updated["userdata_asset"], asset);
    assert_eq!(updated["userdata_asset_refresh"], "on_start");
    assert!(updated.get("userdata").is_none());
    let mut input = form();
    input.userdata = "echo back".into();
    let restored = super::merge::merge_guided(&updated, input.spec().unwrap());
    assert_eq!(restored["userdata"], "echo back");
    assert!(restored.get("userdata_asset").is_none());
    assert!(restored.get("userdata_asset_refresh").is_none());
}

#[test]
fn boot_summary_names_the_userdata_source() {
    use super::guided::boot_summary;
    assert_eq!(
        boot_summary(0, true, false, Some("agent-init")),
        "0 inline files · Userdata asset agent-init"
    );
    assert_eq!(
        boot_summary(2, false, true, None),
        "2 inline files · Userdata configured"
    );
    assert_eq!(boot_summary(1, false, false, None), "1 inline files");
}

#[test]
fn guided_remote_routes_preserve_dns_and_explicit_direct_clears_a_proxy() {
    let mut input = form();
    input.source = "remote".into();
    input.rootfs = "https://images.example.com/root.ext4".into();
    input.rootfs_sha = "a".repeat(64);
    input.connection = Some(firemage_wire::OutboundConnection {
        route: firemage_wire::OutboundRoute::Proxy {
            proxy: "11111111-1111-1111-1111-111111111111".into(),
        },
        dns: Some(firemage_wire::DestinationDns::Server),
    });
    let original = input.spec().unwrap();
    let mut edited = form();
    edited.source = "remote".into();
    edited.rootfs = "https://images.example.com/root.ext4".into();
    edited.rootfs_sha = "a".repeat(64);
    edited.connection = Some(firemage_wire::OutboundConnection::direct());
    let merged = super::merge::merge_guided(&original, edited.spec().unwrap());
    assert_eq!(
        merged["rootfs"]["connection"],
        json!({"route":{"mode":"direct"}})
    );
    assert_eq!(original["rootfs"]["connection"]["dns"], "server");
}

#[test]
fn storage_connection_edits_preserve_other_sources_and_initialize_only_new_routes() {
    let original = json!({"initrd":{"kind":"remote","url":"https://images.example.com/initrd","sha256":"a".repeat(64)},"drives":[{"id":"old","asset":{"kind":"remote","url":"https://images.example.com/data","sha256":"a".repeat(64)}}]});
    let mut edited = original.clone();
    edited["drives"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"new","asset":{"kind":"oci","image":"alpine:3.22","size_mib":32}}));
    super::storage_connections::ensure_new_connections(&mut edited, &original);
    assert!(edited["initrd"].get("connection").is_none());
    assert!(edited["drives"][0]["asset"].get("connection").is_none());
    assert_eq!(
        edited["drives"][1]["asset"]["connection"]["route"]["mode"],
        "direct"
    );
    let toml = super::spec::to_toml(&edited).unwrap();
    let updated = super::storage_connections::update_connection(
        &toml,
        None,
        firemage_wire::OutboundConnection::direct(),
    )
    .unwrap();
    let parsed: serde_json::Value = toml::from_str(&updated).unwrap();
    assert_eq!(parsed["drives"], edited["drives"]);
    assert_eq!(parsed["initrd"]["connection"]["route"]["mode"], "direct");
}

#[test]
fn description_is_trimmed_into_the_spec_and_omitted_when_blank() {
    let mut input = form();
    assert!(input.clone().spec().unwrap().get("description").is_none());
    input.description = "  Release builds ".into();
    assert_eq!(
        input.clone().spec().unwrap()["description"],
        "Release builds"
    );
    input.description = "a".repeat(firemage_wire::MAX_DESCRIPTION_CHARS + 1);
    assert!(input.clone().spec().is_err());
    assert!(input.draft().is_ok());
}
