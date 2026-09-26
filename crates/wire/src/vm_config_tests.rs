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
}
