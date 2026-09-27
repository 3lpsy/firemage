use super::{AppliedAction, AppliedResource, ManifestApplied, ManifestApply, ManifestDocument};
use serde_json::{Value, json};

fn document() -> Value {
    json!({
        "version": 1,
        "kernels": [{"name": "vmlinux-6.1", "alias": "linux"}],
        "assets": [{"alias": "source"}],
        "secrets": ["token"],
        "networks": [{"name": "ci", "subnet": "10.77.1.0/29", "gateway": "10.77.1.1"}],
        "upstream_proxies": [{"alias": "corp", "proxy": {"url": "http://proxy.internal:3128"}}],
        "egress": [{"alias": "github", "upstream_proxy": "corp", "policy": {}}],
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
fn error(mut value: Value, edit: impl FnOnce(&mut Value)) -> String {
    edit(&mut value);
    let result = parse(value).and_then(|doc| doc.validate(false));
    format!("{:#}", result.unwrap_err())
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
    assert!(
        error(d(), |v| {
            v["assets"][0]["url"] = "https://x/y".into();
            v["assets"][0]["filename"] = "a.tar".into();
        })
        .contains("url needs a sha256")
    );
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
        error(d(), |v| v["egress"][0]["upstream_proxy"] =
            "bad alias\n".into())
        .contains("alias")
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
