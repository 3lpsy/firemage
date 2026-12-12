use crate::{VmAction, VmKind, VmSpec};
use serde_json::json;

fn spec(value: serde_json::Value) -> VmSpec {
    serde_json::from_value(value).unwrap()
}

#[test]
fn kind_accepts_legacy_names_and_emits_the_new_ones() {
    for (input, kind) in [
        ("job", VmKind::Job),
        ("one-shot", VmKind::Job),
        ("persistent", VmKind::Persistent),
        ("keep-alive", VmKind::Persistent),
    ] {
        assert_eq!(
            serde_json::from_value::<VmKind>(json!(input)).unwrap(),
            kind
        );
    }
    assert_eq!(serde_json::to_value(VmKind::Job).unwrap(), json!("job"));
    assert_eq!(
        serde_json::to_value(VmKind::Persistent).unwrap(),
        json!("persistent")
    );
}

#[test]
fn implied_kind_covers_every_stored_shape_and_normalization_makes_it_explicit() {
    let oci = json!({"kind":"oci","image":"example/runner:stable"});
    let mut legacy_keep_alive =
        spec(json!({"name":"a","rootfs":oci,"workload":{"mode":"keep-alive"}}));
    assert_eq!(legacy_keep_alive.kind(), VmKind::Persistent);
    let legacy_one_shot = spec(
        json!({"name":"b","rootfs":oci,"workload":{"mode":"one-shot","command":["/bin/true"]}}),
    );
    assert_eq!(legacy_one_shot.kind(), VmKind::Job);
    assert_eq!(spec(json!({"name":"c","rootfs":oci})).kind(), VmKind::Job);
    assert_eq!(
        spec(json!({"name":"d","rootfs":{"kind":"local","path":"/disk"}})).kind(),
        VmKind::Persistent
    );
    assert_eq!(
        spec(json!({"name":"e","kind":"persistent","rootfs":oci})).kind(),
        VmKind::Persistent
    );
    legacy_keep_alive.normalize_kind();
    let stored = serde_json::to_value(&legacy_keep_alive).unwrap();
    assert_eq!(stored["kind"], "persistent");
    assert!(
        stored.get("workload").is_none(),
        "empty workload is dropped"
    );
    let mut with_command = legacy_one_shot.clone();
    with_command.normalize_kind();
    let stored = serde_json::to_value(&with_command).unwrap();
    assert_eq!(stored["kind"], "job");
    assert_eq!(stored["workload"], json!({"command":["/bin/true"]}));
}

#[test]
fn seed_init_is_required_for_persistent_oci_guests_and_command_overrides() {
    let oci = json!({"kind":"oci","image":"example/runner:stable"});
    assert!(!spec(json!({"name":"a","rootfs":oci})).is_seed_init_required());
    assert!(spec(json!({"name":"b","kind":"persistent","rootfs":oci})).is_seed_init_required());
    assert!(
        spec(json!({"name":"c","kind":"job","rootfs":oci,"workload":{"command":["/bin/true"]}}))
            .is_seed_init_required()
    );
    assert!(
        !spec(json!({"name":"d","kind":"persistent","rootfs":{"kind":"local","path":"/disk"}}))
            .is_seed_init_required()
    );
}

#[test]
fn jobs_require_a_managed_vm_and_start_parses_with_or_without_overrides() {
    let external = spec(json!({
        "name":"ext","kind":"job","security":{"mode":"external"},"socket":"/run/fc.sock"
    }));
    assert!(
        external
            .validate()
            .unwrap_err()
            .to_string()
            .contains("Job VMs")
    );
    assert!(matches!(
        serde_json::from_value::<VmAction>(json!({"action":"start"})).unwrap(),
        VmAction::Start { overrides: None }
    ));
    let action: VmAction =
        serde_json::from_value(json!({"action":"start","overrides":{"vcpus":2}})).unwrap();
    assert!(matches!(action, VmAction::Start { overrides: Some(o) } if o.vcpus == Some(2)));
    assert_eq!(
        serde_json::to_value(VmAction::start()).unwrap(),
        json!({"action":"start"})
    );
}

#[test]
fn tty_workloads_need_web_terminal_and_no_serial_input() {
    let oci = json!({"kind":"oci","image":"example/runner:stable"});
    let tty = |extra: serde_json::Value| {
        let mut value = json!({"name":"agent","kind":"job","rootfs":oci,"web_terminal":{},
            "workload":{"tty":true}});
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        spec(value)
    };
    let valid = tty(json!({}));
    valid.validate().unwrap();
    assert!(
        valid.is_seed_init_required(),
        "a TTY Job needs the init that sources workload.sh"
    );
    let mut normalized = valid.clone();
    normalized.normalize_kind();
    assert_eq!(
        serde_json::to_value(&normalized).unwrap()["workload"],
        json!({"tty":true})
    );
    let error = |value: serde_json::Value| tty(value).validate().unwrap_err().to_string();
    assert!(error(json!({"web_terminal":null})).contains("needs web_terminal"));
    assert!(error(json!({"terminal":true})).contains("use vm attach"));
    let local = json!({"rootfs":{"kind":"local","path":"/disk"},"kind":"persistent"});
    assert!(error(local).contains("managed OCI"));
    assert!(error(json!({"workload":{"tty_serial":false}})).contains("only with workload.tty"));
    let quiet = tty(json!({"workload":{"tty":true,"tty_serial":false}}));
    quiet.validate().unwrap();
    let main = crate::main_config(&quiet).unwrap();
    assert!(!main.serial);
    assert!(crate::main_config(&spec(json!({"name":"plain","rootfs":oci}))).is_none());
}

#[test]
fn legacy_attachment_identity_assignment_keeps_live_fields_live() {
    let before = spec(json!({"name":"legacy", "attachments":[{
        "asset_id":"00000000-0000-4000-8000-000000000001",
        "destination":"/workspace/config"
    }]}));
    let mut after = before.clone();
    after.name = "renamed".into();
    after.attachments[0].attachment_id = Some("00000000-0000-4000-8000-000000000002".into());
    assert_eq!(
        crate::vm_changed_fields(&before, &after).unwrap(),
        [crate::VmChangedField {
            field: "name".into(),
            requires_restart: false,
        }]
    );
    let mut migrated = after.clone();
    migrated.name = before.name.clone();
    assert!(
        crate::vm_changed_fields(&before, &migrated)
            .unwrap()
            .is_empty()
    );
    for (field, value) in [
        ("asset_id", json!("00000000-0000-4000-8000-000000000003")),
        ("destination", json!("/workspace/other")),
        ("uid", json!(1000)),
        ("gid", json!(1000)),
        ("mode", json!(0o600)),
        ("refresh", json!("on_start")),
        ("install", json!("once")),
        ("directory_mode", json!("overlay")),
    ] {
        let mut value_after = serde_json::to_value(&migrated).unwrap();
        value_after["attachments"][0][field] = value;
        let changed = spec(value_after);
        assert_eq!(
            crate::vm_changed_fields(&before, &changed).unwrap(),
            [crate::VmChangedField {
                field: "attachments".into(),
                requires_restart: true,
            }],
            "{field}"
        );
    }
    for identity in [None, Some("00000000-0000-4000-8000-000000000004".into())] {
        let mut changed = migrated.clone();
        changed.attachments[0].attachment_id = identity;
        assert_eq!(
            crate::vm_changed_fields(&migrated, &changed).unwrap(),
            [crate::VmChangedField {
                field: "attachments".into(),
                requires_restart: true,
            }]
        );
    }
}

#[test]
fn terminal_commands_users_and_sessions_are_live_but_limits_need_a_restart() {
    let before = spec(json!({"name":"shell","web_terminal":{}}));
    let after = spec(json!({"name":"shell","web_terminal":{
        "command":["/bin/bash"], "user":"agent", "sessions":{"claude":{}}, "max_sessions":4}}));
    let fields: Vec<_> = crate::vm_changed_fields(&before, &after)
        .unwrap()
        .into_iter()
        .map(|field| (field.field, field.requires_restart))
        .collect();
    assert_eq!(
        fields,
        [
            ("web_terminal.command".to_owned(), false),
            ("web_terminal.max_sessions".to_owned(), true),
            ("web_terminal.sessions".to_owned(), false),
            ("web_terminal.user".to_owned(), false),
        ]
    );
}

#[test]
fn keep_latest_is_a_live_job_setting_from_1_to_1000() {
    let oci = json!({"kind":"oci","image":"example/runner:stable"});
    let job = |keep: u32| spec(json!({"name":"j","kind":"job","rootfs":oci,"keep_latest":keep}));
    for keep in [1, 1000] {
        job(keep).validate().unwrap();
    }
    for keep in [0, 1001] {
        let error = job(keep).validate().unwrap_err().to_string();
        assert!(error.contains("1-1000"), "{error}");
    }
    let persistent = spec(json!({"name":"p","kind":"persistent","rootfs":oci,"keep_latest":3}));
    let error = persistent.validate().unwrap_err().to_string();
    assert!(error.contains("Job VMs"), "{error}");
    assert_eq!(persistent.retained_runs(), None);
    let unset = spec(json!({"name":"j","kind":"job","rootfs":oci}));
    assert_eq!(unset.retained_runs(), None);
    let stored = serde_json::to_value(&unset).unwrap();
    assert!(stored.get("keep_latest").is_none());
    assert_eq!(job(3).retained_runs(), Some(3));
    assert_eq!(
        crate::vm_changed_fields(&unset, &job(3)).unwrap(),
        [crate::VmChangedField {
            field: "keep_latest".into(),
            requires_restart: false
        }]
    );
}

#[test]
fn volumes_need_a_persistent_vm_and_distinct_disks() {
    let volumed = |extra: serde_json::Value| {
        let mut value = json!({
            "name":"cached","kind":"persistent",
            "rootfs":{"kind":"oci","image":"example/agent:1"},
            "volumes":[{"name":"cache","size_mib":131072,"guest_path":"/cache"}]
        });
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        spec(value)
    };
    let valid = volumed(json!({}));
    valid.validate().unwrap();
    let encoded = serde_json::to_value(&valid).unwrap();
    assert!(encoded.get("mounts").is_none());
    let decoded: VmSpec = serde_json::from_value(encoded).unwrap();
    assert!(decoded.mounts.is_empty());
    assert_eq!(valid.volumes[0].drive_id(), "volume_cache");
    assert_eq!(valid.volumes[0].file_name(), "volume-cache.ext4");
    let error = |extra: serde_json::Value| volumed(extra).validate().unwrap_err().to_string();
    assert!(error(json!({"kind":"job"})).contains("Persistent"));
    let byo = json!({"rootfs":{"kind":"local","path":"/disk"}});
    let byo = volumed(byo);
    byo.validate().unwrap();
    assert!(byo.is_guest_agent_enabled());
    assert!(!byo.is_guest_agent_injected());
    volumed(json!({"rootfs":{"kind":"local","path":"/disk"},"web_terminal":{}}))
        .validate()
        .unwrap();
    for size in [63, 2_097_153] {
        let volumes = json!([{"name":"cache","size_mib":size,"guest_path":"/cache"}]);
        assert!(error(json!({"volumes":volumes})).contains("size_mib"));
    }
    let drives = json!([{"id":"volume_cache","asset":{"kind":"local","path":"/data.img"}}]);
    assert!(error(json!({"drives":drives})).contains("reserved for volume"));
    let mounts =
        json!([{"mount_id":"00000000-0000-4000-8000-000000000001","guest_path":"/cache/"}]);
    assert!(error(json!({"mounts":mounts})).contains("synchronized mount"));
    let mounts =
        json!([{"mount_id":"00000000-0000-4000-8000-000000000001","guest_path":"/cache/project"}]);
    volumed(json!({"mounts": mounts})).validate().unwrap();
    let volumes = json!([{"name":"agent-cache","size_mib":64,"guest_path":"/cache"}]);
    assert!(error(json!({"volumes":volumes})).contains("volume names"));
    let unknown = json!([{"name":"cache","size_mib":64,"guest_path":"/cache","grow":true}]);
    assert!(serde_json::from_value::<VmSpec>(json!({"name":"x","volumes":unknown})).is_err());
    let plain = spec(json!({"name":"plain"}));
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("volumes")
            .is_none()
    );
}

#[test]
fn userdata_asset_is_an_id_exclusive_with_inline_userdata() {
    let id = "00000000-0000-4000-8000-000000000001";
    let both = spec(json!({"name":"a","userdata":"echo hi","userdata_asset":id}));
    assert!(
        both.validate()
            .unwrap_err()
            .to_string()
            .contains("not both")
    );
    assert!(
        spec(json!({"name":"a","userdata_asset":"agent-init"}))
            .validate()
            .is_err()
    );
    let asset = spec(json!({"name":"a","userdata_asset":id,
        "attachments":[{"asset_id":id,"destination":"/etc/init.sh"}]}));
    asset.validate().unwrap();
    assert!(asset.is_userdata_configured());
    assert_eq!(asset.asset_ids().collect::<Vec<_>>(), [id, id]);
    let plain = spec(json!({"name":"a"}));
    assert!(!plain.is_userdata_configured());
    assert!(
        !serde_json::to_string(&plain)
            .unwrap()
            .contains("userdata_asset")
    );
}

#[test]
fn userdata_text_must_be_utf8_without_nul_up_to_the_cap() {
    assert_eq!(
        crate::ensure_userdata_text(b"#!/bin/sh\n").unwrap(),
        "#!/bin/sh\n"
    );
    assert!(crate::ensure_userdata_text(b"echo\0").is_err());
    assert!(crate::ensure_userdata_text(&[0xc3]).is_err());
    let large = vec![b'#'; crate::USERDATA_MAX_BYTES as usize + 1];
    assert!(crate::ensure_userdata_text(&large).is_err());
}
#[test]
fn remote_kernel_proxy_participates_in_manifest_rebinding_and_resource_references() {
    let mut spec: crate::VmSpec = serde_json::from_value(serde_json::json!({
        "name":"remote-kernel", "kernel": {
            "kind":"remote", "url":"https://download.example/kernel", "sha256":"a".repeat(64),
            "connection":{"route":{"mode":"proxy","proxy":"kernel-route"},"dns":"server"}
        }
    }))
    .unwrap();
    assert_eq!(spec.resource_connections().count(), 1);
    let id = "00000000-0000-4000-8000-000000000001";
    spec.map_resource_proxies(|alias| {
        assert_eq!(alias, "kernel-route");
        Ok(id.into())
    })
    .unwrap();
    let connection = spec.resource_connections().next().unwrap();
    assert_eq!(
        connection.route,
        crate::OutboundRoute::Proxy { proxy: id.into() }
    );
    assert_eq!(connection.dns, Some(crate::DestinationDns::Server));
}
