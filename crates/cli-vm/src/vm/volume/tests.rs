use crate::test_args::{Options, Root};
use clap::Parser;

#[test]
fn rebuild_flags_replace_the_oci_image_and_keep_registry_access() {
    use firemage_wire::Asset;
    let cli = Options::try_parse_from([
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
    let Root::Vm(crate::Command::Rebuild {
        image, size_mib, ..
    }) = cli.command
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
    }) = super::rebuilt_rootfs(Some(&current), image, size_mib).unwrap()
    else {
        panic!("OCI rootfs")
    };
    assert_eq!((image.as_str(), size_mib), ("example/agent:2", 4096));
    assert!(registry.is_some());
    assert!(
        super::rebuilt_rootfs(Some(&current), None, None)
            .unwrap()
            .is_none()
    );
    let local: Asset =
        serde_json::from_value(serde_json::json!({"kind":"local","path":"/images/root.ext4"}))
            .unwrap();
    assert!(super::rebuilt_rootfs(Some(&local), None, Some(4096)).is_err());
    for command in [&["list", "agent"][..], &["delete", "agent", "cache"]] {
        let args = ["firemage", "vm", "volume"].iter().chain(command);
        assert!(Options::try_parse_from(args).is_ok(), "{command:?}");
    }
}
