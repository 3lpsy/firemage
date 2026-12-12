use super::form::with_size;
use serde_json::json;

#[test]
fn image_updates_validate_references_and_keep_registry_and_connection() {
    let spec = json!({"kind":"job", "rootfs":{"kind":"oci", "image":"example.com/app:old", "size_mib":4096,
        "registry":{"auth":{"kind":"basic", "username":"builder", "password_secret":"registry-password"}}, "connection":{"route":{"mode":"direct"}}}});
    let rootfs = super::form::rebuilt_rootfs(&spec, " example.com/app:latest ").unwrap();
    let mut expected = spec["rootfs"].clone();
    expected["image"] = "example.com/app:latest".into();
    assert_eq!(rootfs, expected);
    assert!(super::form::rebuilt_rootfs(&spec, "").is_err());
    assert!(super::form::rebuilt_rootfs(&spec, "https://example.com/app:latest").is_err());
    assert!(super::form::rebuilt_rootfs(&spec, "app:bad tag").is_err());
}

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
