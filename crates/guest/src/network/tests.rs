use super::{config, hosts, sysctl};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

const SETUP: &str = r#"{"interface":"eth0","gateway_mac":"02:01:02:03:04:05","addresses":[{"guest":"fd70::2","gateway":"fd70::1","prefix":128}]}"#;

#[test]
fn configuration_is_bounded_regular_and_validated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("network.json");
    fs::write(&path, SETUP).unwrap();
    assert!(config::read(&path).is_ok());
    let alias = directory.path().join("alias");
    symlink(&path, &alias).unwrap();
    assert!(config::read(&alias).is_err());
    fs::write(&path, vec![b' '; 64 * 1024 + 1]).unwrap();
    assert!(
        config::read(&path)
            .unwrap_err()
            .to_string()
            .contains("size limit")
    );
    fs::write(&path, SETUP.replace("eth0", "../all")).unwrap();
    assert!(config::read(&path).is_err());
    fs::write(&path, SETUP.replace("128", "64")).unwrap();
    assert!(config::read(&path).is_err());
}

#[test]
fn hosts_update_preserves_unowned_bytes_and_is_idempotent() {
    let previous = b"127.0.0.1 localhost\n# comment \xff\nfd70::9 gateway.firemage.internal # firemage gateway\n10.0.0.9 unrelated # firemage gateway\n10.0.0.8 existing";
    let output = hosts::render(previous, "fd70::1".parse().unwrap());
    assert!(output.starts_with(b"127.0.0.1 localhost\n# comment \xff\n10.0.0.9 unrelated # firemage gateway\n10.0.0.8 existing\n"));
    assert!(output.ends_with(b"fd70::1\tgateway.firemage.internal # firemage gateway\n"));
    assert_eq!(output, hosts::render(&output, "fd70::1".parse().unwrap()));
    let updated = hosts::render(&output, "10.0.0.1".parse().unwrap());
    assert!(updated.ends_with(b"10.0.0.1\tgateway.firemage.internal # firemage gateway\n"));
    assert!(!updated.windows(7).any(|bytes| bytes == b"fd70::1"));
}

#[test]
fn hosts_write_preserves_mode_and_truncates_old_contents() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("hosts");
    fs::write(&path, b"a much longer old entry").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    hosts::write(&path, b"short\n").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"short\n");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[test]
fn ipv6_controls_are_per_interface_and_disabled_support_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for interface in ["all", "eth0", "eth1"] {
        fs::create_dir(root.join(interface)).unwrap();
        fs::write(root.join(interface).join("disable_ipv6"), b"0\n").unwrap();
        fs::write(root.join(interface).join("accept_ra"), b"1\n").unwrap();
    }
    sysctl::ensure_ipv6(root).unwrap();
    sysctl::configure(root).unwrap();
    assert_eq!(fs::read(root.join("eth0/accept_ra")).unwrap(), b"0\n");
    for interface in ["all", "eth1"] {
        assert_eq!(
            fs::read(root.join(interface).join("accept_ra")).unwrap(),
            b"1\n"
        );
    }
    fs::write(root.join("eth0/disable_ipv6"), b"1\n").unwrap();
    assert!(
        sysctl::ensure_ipv6(root)
            .unwrap_err()
            .to_string()
            .contains("disabled")
    );
    fs::remove_file(root.join("eth0/disable_ipv6")).unwrap();
    assert!(
        sysctl::ensure_ipv6(root)
            .unwrap_err()
            .to_string()
            .contains("kernel support")
    );
}
