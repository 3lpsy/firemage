use crate::{Asset, VmConfigDocument};

#[test]
fn portability_rejects_raw_catalog_ids_host_paths_and_unknown_versions() {
    let make = || {
        serde_json::from_value::<VmConfigDocument>(
            serde_json::json!({"version":1,"kernel_alias":"linux","vm":{"name":"test"}}),
        )
        .unwrap()
    };
    let mut doc = make();
    doc.ensure_portable(false).unwrap();
    doc.version = 2;
    assert!(doc.ensure_portable(false).is_err());
    doc = make();
    doc.vm.kernel = Some(Asset::Kernel {
        name: "kernel-file".into(),
    });
    assert!(doc.ensure_portable(true).is_err());
    doc = make();
    doc.vm.rootfs = Some(Asset::Local {
        path: "/secret/disk".into(),
    });
    assert!(doc.ensure_portable(false).is_err());
    doc.ensure_portable(true).unwrap();
    doc = make();
    doc.vm.socket = Some("/run/private.sock".into());
    assert!(doc.ensure_portable(true).is_err());
    doc = make();
    doc.vm.userdata_asset = Some("00000000-0000-4000-8000-000000000001".into());
    assert!(doc.ensure_portable(true).is_err());
}

#[test]
fn userdata_alias_is_validated_and_exclusive_with_inline_userdata() {
    let parse = |value| serde_json::from_value::<VmConfigDocument>(value).unwrap();
    let doc =
        parse(serde_json::json!({"version":1,"userdata_alias":"agent-init","vm":{"name":"a"}}));
    doc.ensure_portable(false).unwrap();
    let both = parse(
        serde_json::json!({"version":1,"userdata_alias":"agent-init",
        "vm":{"name":"a","userdata":"echo hi"}}),
    );
    assert!(both.ensure_portable(false).is_err());
    let invalid =
        parse(serde_json::json!({"version":1,"userdata_alias":"bad alias\n","vm":{"name":"a"}}));
    assert!(invalid.ensure_portable(false).is_err());
}

#[test]
fn portable_mounts_reject_reserved_and_overlapping_destinations() {
    for paths in [
        ["/proc/data", "/workspace"],
        ["/workspace", "/workspace/nested"],
    ] {
        let document: VmConfigDocument = serde_json::from_value(serde_json::json!({
            "version":1,"vm":{"name":"test"},
            "mounts":[{"name":"a","guest_path":paths[0]}, {"name":"b","guest_path":paths[1]}]
        }))
        .unwrap();
        assert!(document.ensure_portable(false).is_err());
    }
    let document: VmConfigDocument = serde_json::from_value(serde_json::json!({
        "version":1,"vm":{"name":"test"},
        "mounts":[{"name":"a","guest_path":"/workspace"}, {"name":"b","guest_path":"/output"}]
    }))
    .unwrap();
    document.ensure_portable(false).unwrap();
}
