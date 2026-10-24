use super::form::with_size;
use serde_json::json;

#[test]
fn size_edit_preserves_image_registry_and_other_vm_settings() {
    let mut spec = json!({"name":"build", "kind":"persistent", "memory_mib":8192,
        "rootfs":{"kind":"oci", "image":"registry.example/build:1", "size_mib":32768,
            "registry":{"credential_provider":"registry-credentials"}},
        "environment":{"BUILD":"1"}, "volumes":[{"name":"cache", "size_mib":1024}]});
    let updated = with_size(&spec, "65536").unwrap();
    spec["rootfs"]["size_mib"] = 65536.into();
    assert_eq!(updated, spec);
}

#[test]
fn size_edit_rejects_shrinking_invalid_sizes_and_unsupported_disks() {
    let mut spec = json!({"rootfs":{"kind":"oci", "size_mib":32768}});
    for input in [
        "",
        "64.5",
        "-1",
        "0",
        "16384",
        "32768",
        "65537",
        "18446744073709551616",
    ] {
        assert!(with_size(&spec, input).is_err(), "{input}");
    }
    spec["kind"] = "job".into();
    assert!(with_size(&spec, "65536").is_err());
    spec["kind"] = "persistent".into();
    spec["socket"] = "/run/external.sock".into();
    assert!(with_size(&spec, "65536").is_err());
    spec["socket"] = serde_json::Value::Null;
    spec["rootfs"]["kind"] = "local".into();
    assert!(with_size(&spec, "65536").is_err());
}
