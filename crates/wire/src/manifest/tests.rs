use super::{
    AppliedAction, AppliedResource, ManifestApplied, ManifestApply, ManifestDocument,
    ManifestPreflight,
};
use serde_json::{Value, json};

fn document() -> Value {
    json!({
        "version": 1,
        "kernels": [{"name": "vmlinux-6.1", "alias": "linux"}],
        "assets": [{"alias": "source"}],
        "secrets": ["token"],
        "networks": [{"name": "ci", "subnet": "10.77.1.0/29", "gateway": "10.77.1.1"}],
        "upstream_proxies": [{"alias": "corp", "proxy": {"url": "http://proxy.internal:3128"}}],
        "egress": [{"alias": "github", "policy": {"http": {"rules": [{"host": "api.example.com", "upstream": {"mode": "proxy", "proxy": "corp"}}]}}}],
        "vms": [{
            "outputs": [{"path": "firemage/output/result"}],
            "overrides": {"environment": {"CI": "1"}},
            "config": {
                "version": 1, "kernel_alias": "linux", "egress_policy_alias": "github",
                "attachments": [{"alias": "source", "destination": "/opt/source.tar.gz"}],
                "vm": {
                    "name": "build", "kind": "job",
                    "environment": {"TOKEN": {"secret": "token"}},
                    "network": {"network": "ci", "address": "10.77.1.2", "mac": "02:00:00:00:00:02"}
                }
            }
        }]
    })
}
fn parse(value: Value) -> anyhow::Result<ManifestDocument> {
    Ok(serde_json::from_value(value)?)
}

#[test]
fn git_assets_keep_refs_and_require_declared_auth_secrets() {
    let mut value = document();
    value["assets"][0] = json!({"alias":"source", "url":"https://git.example.test/repo.git",
        "git":{"reference":{"kind":"branch","name":"release"},"submodules":true},
        "connection":{"route":{"mode":"direct"}},
        "auth":{"headers":{"Authorization":{"secret":"token","prefix":"Bearer "}}}});
    let doc = parse(value.clone()).unwrap();
    doc.validate(false).unwrap();
    assert!(doc.assets[0].sha256.is_none());
    assert_eq!(doc.assets[0].auth.secret_names(), ["token"]);
    assert!(doc.assets[0].git.as_ref().unwrap().submodules);
    assert!(
        error(value.clone(), |value| value["assets"][0]["auth"]["headers"]
            ["Authorization"]["secret"] =
            "undeclared".into())
        .contains("not declared")
    );
    assert!(
        error(value, |value| value["assets"][0]["sha256"] =
            "0".repeat(64).into())
        .contains("commit pins")
    );
}

#[test]
fn userdata_alias_can_request_refresh_before_resolving_an_asset_id() {
    let mut value = document();
    value["vms"][0]["config"]["userdata_alias"] = "source".into();
    value["vms"][0]["config"]["vm"]["userdata_asset_refresh"] = "on_start".into();
    parse(value).unwrap().validate(false).unwrap();
}
fn error(mut value: Value, edit: impl FnOnce(&mut Value)) -> String {
    edit(&mut value);
    let result = parse(value).and_then(|doc| doc.validate(false));
    format!("{:#}", result.unwrap_err())
}

#[test]
fn socks_manifest_validates_alias_attachments_before_catalog_ids_exist() {
    let mut value = document();
    value["vms"][0]["config"]["vm"]["socks_listener"] = json!({"port":1080,"tcp":false,"udp":true});
    parse(value.clone()).unwrap().validate(false).unwrap();
    assert!(
        error(value.clone(), |v| {
            v["vms"][0]["config"]["egress_policy_alias"] = "unknown".into();
        })
        .contains("unknown egress policy")
    );
    value["vms"][0]["config"]
        .as_object_mut()
        .unwrap()
        .remove("egress_policy_alias");
    parse(value).unwrap().validate(false).unwrap();
}

#[test]
fn documents_round_trip_and_refuse_file_references() {
    let doc = parse(document()).unwrap();
    doc.validate(false).unwrap();
    let again: ManifestDocument =
        serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
    assert_eq!(again.vms[0].outputs, doc.vms[0].outputs);
    assert!(doc.kernels[0].is_reference() && doc.assets[0].is_reference());
    assert_eq!(
        doc.secret_references()
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        ["token"]
    );
    for section in ["kernels", "assets"] {
        let mut value = document();
        value[section][0]["file"] = "kernels/vmlinux".into();
        assert!(parse(value).unwrap_err().to_string().contains("file"));
    }
    let mut value = document();
    value["vms"][0]["file"] = "vms/build.toml".into();
    assert!(parse(value).is_err());
    assert!(parse(json!({"version": 1, "extra": []})).is_err());
}

#[test]
fn validation_covers_shapes_references_and_caps() {
    let d = document;
    assert!(error(d(), |v| v["version"] = 2.into()).contains("version 2"));
    assert!(error(d(), |v| v["kernels"][0]["url"] = "http://x/y".into()).contains("https"));
    assert!(error(d(), |v| v["kernels"][0]["sha256"] = "abc".into()).contains("sha256"));
    assert!(
        error(d(), |v| v["kernels"][0]["url"] = "https://x/y".into())
            .contains("url needs a sha256")
    );
    assert!(error(d(), |v| v["assets"][0]["url"] = "https://x/y".into()).contains("filename"));
    let mut floating = d();
    floating["assets"][0]["url"] = "https://x/y".into();
    floating["assets"][0]["filename"] = "a.tar".into();
    parse(floating).unwrap().validate(false).unwrap();
    assert!(
        error(d(), |v| {
            v["assets"][0]["url"] = "https://x/y".into();
            v["assets"][0]["filename"] = "a/b".into();
        })
        .contains("filename")
    );
    assert!(
        error(d(), |v| v["secrets"] = json!(["bad name"])).contains("must contain 1-64 letters")
    );
    assert!(
        error(d(), |v| v["kernels"] = json!([
            {"name": "a", "alias": "linux"}, {"name": "b", "alias": "linux"}
        ]))
        .contains("duplicate kernel alias")
    );
    assert!(
        error(d(), |v| v["vms"][0]["config"]["kernel_alias"] =
            "other".into())
        .contains("unknown kernel alias")
    );
    assert!(
        error(d(), |v| v["vms"][0]["config"]["userdata_alias"] =
            "init".into())
        .contains("unknown asset alias \"init\"")
    );
    let mut userdata = d();
    userdata["vms"][0]["config"]["userdata_alias"] = "source".into();
    parse(userdata).unwrap().validate(false).unwrap();
    assert!(
        error(
            d(),
            |v| v["egress"][0]["policy"]["http"]["rules"][0]["upstream"]["proxy"] =
                "bad alias\n".into()
        )
        .contains("upstream proxy reference")
    );
    assert!(
        error(d(), |v| v["vms"][0]["config"]["vm"]["environment"] =
            json!({"K": {"secret": "nope"}}))
        .contains("not declared")
    );
    assert!(
        error(d(), |v| v["vms"][0]["config"]["vm"]["kind"] =
            "persistent".into())
        .contains("require kind")
    );
    assert!(
        error(d(), |v| v["vms"][0]["outputs"] =
            json!([{"path": "../etc"}]))
        .contains("guest path")
    );
    let outputs: Vec<Value> = (0..65)
        .map(|i| json!({"path": format!("out/{i}")}))
        .collect();
    assert!(error(d(), |v| v["vms"][0]["outputs"] = outputs.into()).contains("outputs"));
    let secrets: Vec<Value> = (0..257).map(|i| format!("s{i}").into()).collect();
    assert!(error(d(), |v| v["secrets"] = secrets.into()).contains("256 entries"));
    // Local disks pass only when the caller allows them.
    let mut local = document();
    local["vms"][0]["config"]["vm"]["rootfs"] = json!({"kind": "local", "path": "/tmp/disk"});
    let doc = parse(local).unwrap();
    assert!(doc.validate(false).is_err());
    doc.validate(true).unwrap();
}

#[test]
fn apply_requests_default_to_every_vm_and_reject_unknown_start_names() {
    let mut apply: ManifestApply = serde_json::from_value(json!({"document": document()})).unwrap();
    apply.validate().unwrap();
    assert_eq!(apply.start_names(), ["build"]);
    apply.start = Some(vec![]);
    assert!(apply.start_names().is_empty());
    apply.start = Some(vec!["nope".into()]);
    assert!(apply.validate().unwrap_err().to_string().contains("nope"));
    apply.start = Some(vec!["build".into(), "build".into()]);
    assert!(apply.validate().unwrap_err().to_string().contains("twice"));
    assert!(serde_json::from_value::<ManifestApply>(json!({"document": {}, "run": true})).is_err());
    let applied = ManifestApplied {
        vms: vec![AppliedResource::new(
            "build",
            Some("id".into()),
            AppliedAction::Created,
        )],
        ..Default::default()
    };
    let value = serde_json::to_value(&applied).unwrap();
    assert_eq!(value["vms"][0]["action"], "created");
    assert!(value["vms"][0].get("run").is_none());
}

#[test]
fn pending_and_live_vm_results_serialize_only_their_fields() {
    let mut pending = AppliedResource::new("agent", Some("id".into()), AppliedAction::Pending);
    pending.fields = vec!["memory_mib".into()];
    pending.reason = Some("Requires restart: memory_mib".into());
    let value = serde_json::to_value(&pending).unwrap();
    assert_eq!(value["action"], "pending");
    assert_eq!(value["fields"], json!(["memory_mib"]));
    assert_eq!(value["reason"], "Requires restart: memory_mib");
    assert!(value.get("live").is_none());
    let unchanged = serde_json::to_value(AppliedResource::new(
        "agent",
        Some("id".into()),
        AppliedAction::Unchanged,
    ))
    .unwrap();
    for key in ["fields", "live", "reason"] {
        assert!(unchanged.get(key).is_none(), "{key}");
    }
    let old: AppliedResource =
        serde_json::from_value(json!({"key":"agent", "id":"id", "action":"updated"})).unwrap();
    assert!(old.fields.is_empty() && !old.live && old.reason.is_none());
}

#[test]
fn a_pending_vm_without_fields_names_its_reason() {
    let mut pending = AppliedResource::new("agent", Some("id".into()), AppliedAction::Pending);
    pending.reason = Some("VM Stop is in progress".into());
    assert_eq!(
        pending.ensure_runnable().unwrap_err().to_string(),
        "VM agent cannot take changes now (VM Stop is in progress); apply again once it settles"
    );
}

#[test]
fn preflight_pending_names_must_be_references_of_the_document() {
    let preflight = |document: Value, pending: Value| {
        serde_json::from_value::<ManifestPreflight>(
            json!({"document": document, "pending": pending}),
        )
        .unwrap()
        .validate()
    };
    let all = json!({"secrets": ["token"], "assets": ["source"], "kernels": ["vmlinux-6.1"]});
    preflight(document(), all).unwrap();
    for pending in [
        json!({"secrets": ["other"]}),
        json!({"assets": ["other"]}),
        json!({"kernels": ["other"]}),
    ] {
        assert!(preflight(document(), pending.clone()).is_err(), "{pending}");
    }
    // An imported asset is checked through its URL; pending cannot waive that.
    let mut imported = document();
    imported["assets"][0]["url"] = "https://assets.example.test/source.tar.gz".into();
    let error = preflight(imported, json!({"assets": ["source"]})).unwrap_err();
    assert!(error.to_string().contains("pending asset"), "{error}");
}
