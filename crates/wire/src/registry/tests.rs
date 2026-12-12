use crate::{Asset, RegistryAccess, VmSpec};
use serde_json::json;

fn asset(registry: serde_json::Value) -> serde_json::Value {
    json!({"kind":"oci", "image":format!("registry.example/team/image@sha256:{}", "a".repeat(64)), "size_mib":2048, "registry":registry})
}

#[test]
fn registry_access_roundtrips_only_secret_references() {
    let input = asset(
        json!({"auth":{"kind":"basic", "username":"robot", "password_secret":"pull-password"}, "token_realm":"https://auth.example/token", "ca_secret":"registry-ca"}),
    );
    let spec: VmSpec = serde_json::from_value(json!({"name":"oci", "rootfs":input})).unwrap();
    spec.validate().unwrap();
    let Asset::Oci {
        registry: Some(access),
        ..
    } = spec.rootfs.as_ref().unwrap()
    else {
        panic!("OCI access missing")
    };
    assert_eq!(access.secret_names(), vec!["pull-password", "registry-ca"]);
    assert!(!access.is_anonymous());
    let stored = serde_json::to_value(spec).unwrap();
    assert_eq!(
        stored["rootfs"]["registry"]["auth"]["password_secret"],
        "pull-password"
    );
    assert!(
        stored["rootfs"]["registry"]["auth"]
            .get("password")
            .is_none()
    );
    assert!(serde_json::from_value::<Asset>(asset(json!({"auth":{"kind":"basic", "username":"robot", "password_secret":"ref", "password":"inline-value"}}))).is_err());
}

#[test]
fn rootfs_auth_edit_preserves_the_registry_endpoint_and_trust_settings() {
    let mut rootfs = asset(json!({
        "auth":{"kind":"basic","username":"pull","password_secret":"old-password"},
        "token_realm":"https://auth.example/token", "ca_secret":"registry-ca"
    }));
    let spec = |rootfs: &serde_json::Value| -> VmSpec {
        serde_json::from_value(json!({"name":"app","kind":"persistent","rootfs":rootfs})).unwrap()
    };
    let before = spec(&rootfs);
    rootfs["registry"]["auth"]["password_secret"] = json!("new-password");
    assert!(before.is_rootfs_auth_edit(&spec(&rootfs)));

    for (field, value) in [
        ("token_realm", "https://other.example/token"),
        ("ca_secret", "other-ca"),
    ] {
        let mut changed = rootfs.clone();
        changed["registry"][field] = json!(value);
        assert!(!before.is_rootfs_auth_edit(&spec(&changed)));
    }
}

#[test]
fn registry_realm_and_secret_references_are_validated() {
    for realm in [
        "http://auth.example/token",
        "https://user:password@auth.example/token",
        "https://auth.example/token?credential=value",
        "https://auth.example/token#fragment",
        "https://auth.example/\ntoken",
    ] {
        let access: RegistryAccess = serde_json::from_value(json!({"token_realm":realm})).unwrap();
        assert!(access.validate().is_err(), "accepted unsafe realm");
    }
    for auth in [
        json!({"kind":"basic","username":"user:other","password_secret":"valid"}),
        json!({"kind":"bearer","token_secret":"../secret"}),
        json!({"kind":"basic","username":"robot","password_secret":""}),
    ] {
        let access: RegistryAccess = serde_json::from_value(json!({"auth":auth})).unwrap();
        assert!(access.validate().is_err());
    }
}

#[test]
fn oci_assets_validate_optional_digest_and_bounded_disk_before_definition() {
    for (image, size) in [
        ("alpine:".to_owned(), 2048),
        ("alpine:-invalid".to_owned(), 2048),
        ("alpine@sha256:".to_owned(), 2048),
        (format!("alpine@sha512:{}", "a".repeat(128)), 2048),
        (format!("alpine@sha256:{}", "A".repeat(64)), 2048),
        (format!("image@sha256:{}", "a".repeat(64)), 65537),
        (
            format!("https://registry.example/image@sha256:{}", "a".repeat(64)),
            2048,
        ),
    ] {
        let spec: VmSpec = serde_json::from_value(
            json!({"name":"invalid", "rootfs":{"kind":"oci","image":image,"size_mib":size}}),
        )
        .unwrap();
        assert!(spec.validate().is_err());
    }
    let spec: VmSpec = serde_json::from_value(json!({"name":"anonymous", "rootfs":{"kind":"oci","image":format!("alpine@sha256:{}", "a".repeat(64))}})).unwrap();
    spec.validate().unwrap();
    for image in [
        "alpine",
        "alpine:latest",
        "registry.example:5000/team/opencode:1.18.30",
        "registry.example/team/opencode:latest",
    ] {
        let spec: VmSpec =
            serde_json::from_value(json!({"name":"tagged", "rootfs":{"kind":"oci","image":image}}))
                .unwrap();
        spec.validate().unwrap();
    }
    for size in [32768, 65536] {
        let spec: VmSpec = serde_json::from_value(json!({"name":"large", "rootfs":{
            "kind":"oci", "image":"alpine:latest", "size_mib":size
        }}))
        .unwrap();
        spec.validate().unwrap();
    }
}

// Remote disks are checked at define and import, not first at prepare.
#[test]
fn remote_disks_require_an_https_url_and_a_sha256_digest() {
    let remote = |url: &str, sha256: &str| {
        let spec: VmSpec = serde_json::from_value(json!({"name":"remote", "rootfs":{
            "kind":"remote", "url":url, "sha256":sha256
        }}))
        .unwrap();
        spec.validate()
    };
    let digest = "a".repeat(64);
    remote("https://example.com/disk.ext4", &digest).unwrap();
    for (url, sha256) in [
        ("http://example.com/disk.ext4", digest.as_str()),
        ("https://user:pass@example.com/disk.ext4", digest.as_str()),
        ("not a url", digest.as_str()),
        ("https://example.com/disk.ext4", "abc"),
        ("https://example.com/disk.ext4", &"z".repeat(64)),
    ] {
        assert!(remote(url, sha256).is_err(), "{url} {sha256}");
    }
}

#[test]
fn only_a_new_root_image_counts_as_a_replacement() {
    let spec = |rootfs: &serde_json::Value| -> VmSpec {
        serde_json::from_value(json!({"name":"app","kind":"persistent","rootfs":rootfs})).unwrap()
    };
    let rootfs = asset(json!({"auth":{"kind":"basic","username":"pull","password_secret":"old"}}));
    let before = spec(&rootfs);
    let mut rotated = rootfs.clone();
    rotated["registry"]["auth"]["password_secret"] = json!("new");
    let mut grown = rootfs.clone();
    grown["size_mib"] = json!(4096);
    let mut image = rootfs.clone();
    image["image"] = json!(format!(
        "registry.example/team/image@sha256:{}",
        "b".repeat(64)
    ));

    assert!(!before.is_rootfs_replaced(&before.clone()));
    assert!(!before.is_rootfs_replaced(&spec(&rotated)));
    assert!(before.is_rootfs_growth(&spec(&grown)));
    assert!(!before.is_rootfs_replaced(&spec(&grown)));
    assert!(before.is_rootfs_replaced(&spec(&image)));
    assert!(!spec(&grown).is_rootfs_growth(&before));
}
