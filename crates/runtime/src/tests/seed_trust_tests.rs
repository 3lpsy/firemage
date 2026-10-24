use std::{os::unix::fs::PermissionsExt, path::Path};

const CA: &str = "-----BEGIN CERTIFICATE-----\nfirst\n-----END CERTIFICATE-----\n";

/// A guest root with the seeded CA, one anchors directory and an optional recording tool stub.
fn guest(anchors: &str, tool: Option<(&str, i32)>) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    std::fs::create_dir_all(path.join("firemage/input/firemage")).unwrap();
    std::fs::write(path.join("firemage/input/firemage/ca.pem"), CA).unwrap();
    std::fs::create_dir_all(path.join(anchors.trim_start_matches('/'))).unwrap();
    if let Some((tool, status)) = tool {
        let stub = path.join(tool.trim_start_matches('/'));
        std::fs::create_dir_all(stub.parent().unwrap()).unwrap();
        std::fs::write(
            &stub,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >>'{}/calls'\nexit {status}\n",
                path.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    root
}
fn run(root: &Path) -> std::process::Output {
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(super::script(root.to_str().unwrap()))
        .output()
        .unwrap()
}
fn calls(root: &Path) -> String {
    std::fs::read_to_string(root.join("calls")).unwrap_or_default()
}

#[test]
fn each_layout_installs_the_anchor_once_and_reruns_only_on_change() {
    for (anchors, tool, target, args) in [
        (
            "/etc/pki/ca-trust/source/anchors",
            "/usr/bin/update-ca-trust",
            "firemage-egress.pem",
            "extract\n",
        ),
        (
            "/etc/ca-certificates/trust-source/anchors",
            "/usr/bin/update-ca-trust",
            "firemage-egress.pem",
            "extract\n",
        ),
        (
            "/usr/local/share/ca-certificates",
            "/usr/sbin/update-ca-certificates",
            "firemage-egress.crt",
            "\n",
        ),
        (
            "/etc/pki/trust/anchors",
            "/usr/sbin/update-ca-certificates",
            "firemage-egress.pem",
            "\n",
        ),
    ] {
        let root = guest(anchors, Some((tool, 0)));
        let anchor = root
            .path()
            .join(anchors.trim_start_matches('/'))
            .join(target);
        assert!(run(root.path()).status.success(), "{anchors}");
        assert_eq!(std::fs::read_to_string(&anchor).unwrap(), CA, "{anchors}");
        let mode = std::fs::metadata(&anchor).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
        assert_eq!(calls(root.path()), args, "{anchors}");
        assert!(run(root.path()).status.success());
        assert_eq!(calls(root.path()), args, "unchanged anchor skips {tool}");
        let changed = CA.replace("first", "second");
        std::fs::write(root.path().join("firemage/input/firemage/ca.pem"), &changed).unwrap();
        assert!(run(root.path()).status.success());
        assert_eq!(std::fs::read_to_string(&anchor).unwrap(), changed);
        assert_eq!(calls(root.path()), format!("{args}{args}"));
    }
}

#[test]
fn missing_tool_or_ca_leaves_the_guest_unchanged() {
    let root = guest("/usr/local/share/ca-certificates", None);
    let output = run(root.path());
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("no system trust tool"));
    let anchors = root.path().join("usr/local/share/ca-certificates");
    assert_eq!(std::fs::read_dir(&anchors).unwrap().count(), 0);

    let root = guest(
        "/usr/local/share/ca-certificates",
        Some(("/usr/sbin/update-ca-certificates", 0)),
    );
    std::fs::remove_file(root.path().join("firemage/input/firemage/ca.pem")).unwrap();
    assert!(run(root.path()).status.success());
    assert!(calls(root.path()).is_empty());
}

#[test]
fn failures_remove_the_anchor_so_the_next_boot_retries() {
    let anchors = "/usr/local/share/ca-certificates";
    let root = guest(anchors, Some(("/usr/sbin/update-ca-certificates", 1)));
    let directory = root.path().join(anchors.trim_start_matches('/'));
    assert!(!run(root.path()).status.success());
    assert!(!directory.join("firemage-egress.crt").exists());
    assert_eq!(calls(root.path()), "\n");

    // An unwritable temporary path fails before the tool runs, even as root.
    let root = guest(anchors, Some(("/usr/sbin/update-ca-certificates", 0)));
    let directory = root.path().join(anchors.trim_start_matches('/'));
    std::fs::create_dir(directory.join(".firemage-egress.tmp")).unwrap();
    assert!(!run(root.path()).status.success());
    assert!(!directory.join("firemage-egress.crt").exists());
    assert!(calls(root.path()).is_empty());
}
