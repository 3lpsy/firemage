use crate::{
    cases::{
        CASES, KERNEL_TEST_BINS, PasswdUser, TestSummary, hardware_worker_uid,
        parse_libtest_summary, select_non_root_user, validate_balloon_config, validate_hw_report,
    },
    lane::{GUEST_BUNDLE_PATH, HARDWARE_KERNEL_BUNDLE_PATH, HOST_BUNDLE_PATH, ensure_bundle_files},
    root::Arguments,
};
use firemage_test_host::host::IdRange;
use serde_json::json;
use std::{path::PathBuf, time::Duration};

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn case_inventory_includes_hardware_and_kernel_tests() {
    assert!(CASES.contains(&"hardware"));
    assert!(CASES.contains(&"kernel-tests"));
    assert_eq!(CASES.len(), 13);
    assert_eq!(KERNEL_TEST_BINS.len(), 9);
}

#[test]
fn session_arguments_parse_bundle_root_and_new_cases() {
    let args = strings(&[
        "--firemage",
        "/bundle/bin/firemage",
        "--guest",
        "/bundle/bin/firemage-guest",
        "--bundle-root",
        "/bundle",
        "--cases",
        "hardware,kernel-tests",
        "--budget-seconds",
        "3600",
    ]);
    let parsed = Arguments::parse(&args).unwrap();
    assert_eq!(parsed.firemage, PathBuf::from("/bundle/bin/firemage"));
    assert_eq!(parsed.guest, PathBuf::from("/bundle/bin/firemage-guest"));
    assert_eq!(parsed.bundle_root, PathBuf::from("/bundle"));
    assert_eq!(parsed.cases, strings(&["hardware", "kernel-tests"]));
    assert_eq!(parsed.budget, Duration::from_secs(3600));

    let relative = strings(&[
        "--firemage",
        "/bundle/bin/firemage",
        "--guest",
        "/bundle/bin/firemage-guest",
        "--bundle-root",
        "relative/bundle",
        "--cases",
        "hardware",
        "--budget-seconds",
        "60",
    ]);
    assert!(Arguments::parse(&relative).is_err());
    let unknown = strings(&[
        "--firemage",
        "/bundle/bin/firemage",
        "--guest",
        "/bundle/bin/firemage-guest",
        "--bundle-root",
        "/bundle",
        "--cases",
        "nonexistent",
        "--budget-seconds",
        "60",
    ]);
    assert!(Arguments::parse(&unknown).is_err());
}

#[test]
fn ensure_bundle_files_checks_only_requested_cases() {
    let root = std::env::temp_dir().join(format!(
        "firemage-acceptance-bundle-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let write = |rel: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"bin").unwrap();
    };
    write(HOST_BUNDLE_PATH);
    write(GUEST_BUNDLE_PATH);
    ensure_bundle_files(&root, &strings(&["lifecycle"])).unwrap();
    assert!(ensure_bundle_files(&root, &strings(&["hardware"])).is_err());
    assert!(ensure_bundle_files(&root, &strings(&["kernel-tests"])).is_err());

    write(HARDWARE_KERNEL_BUNDLE_PATH);
    ensure_bundle_files(&root, &strings(&["hardware"])).unwrap();
    assert!(ensure_bundle_files(&root, &strings(&["kernel-tests"])).is_err());

    for bin in KERNEL_TEST_BINS {
        write(bin);
    }
    ensure_bundle_files(&root, &strings(&["hardware", "kernel-tests"])).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn balloon_config_and_hw_report_validation_enforce_exact_contract() {
    let valid = json!({
        "amount_mib": 0,
        "deflate_on_oom": true,
        "free_page_reporting": true,
        "free_page_hinting": false,
        "stats_polling_interval_s": 0
    });
    validate_balloon_config(&valid).unwrap();
    for (field, value) in [
        ("amount_mib", json!(32)),
        ("deflate_on_oom", json!(false)),
        ("free_page_reporting", json!(false)),
        ("free_page_hinting", json!(true)),
        ("stats_polling_interval_s", json!(5)),
    ] {
        let mut bad = valid.clone();
        bad[field] = value;
        assert!(validate_balloon_config(&bad).is_err(), "{field}");
    }

    let report =
        "uname=6.12.111-firemage-hardware\nvhci_nports=16\nballoon_dev=virtio3\nreclaim_io=ok\n";
    validate_hw_report(report).unwrap();
    assert!(validate_hw_report(&report.replace("-firemage-hardware", "-generic")).is_err());
    assert!(validate_hw_report(&report.replace("vhci_nports=16", "vhci_nports=0")).is_err());
    assert!(validate_hw_report(&report.replace("balloon_dev=virtio3", "balloon_dev=")).is_err());
    assert!(validate_hw_report(&report.replace("reclaim_io=ok", "reclaim_io=fail")).is_err());

    assert_eq!(
        hardware_worker_uid(IdRange {
            base: 100_000,
            count: 64
        }),
        65534
    );
    assert_eq!(
        hardware_worker_uid(IdRange {
            base: 65500,
            count: 64
        }),
        1
    );
}

#[test]
fn select_non_root_user_prefers_sudo_user_with_login_shell() {
    let passwd = "\
root:x:0:0:root:/root:/bin/bash
daemon:x:2:2:daemon:/sbin:/sbin/nologin
nobody:x:65534:65534:Kernel Overflow User:/:/sbin/nologin
fedora:x:1000:1000:Fedora:/home/fedora:/bin/bash
runner:x:1001:1001:Runner:/home/runner:/bin/sh
";
    assert_eq!(
        select_non_root_user(passwd, Some("runner")),
        Some(PasswdUser {
            name: "runner".into(),
            uid: 1001,
            gid: 1001,
        })
    );
    assert_eq!(
        select_non_root_user(passwd, Some("nobody")),
        Some(PasswdUser {
            name: "fedora".into(),
            uid: 1000,
            gid: 1000,
        })
    );
    assert_eq!(
        select_non_root_user("root:x:0:0:root:/root:/bin/bash\n", None),
        None
    );
}

#[test]
fn parse_libtest_summary_handles_libtest_and_libtest_mimic() {
    let libtest = "\
running 10 tests
test routing::tests::kernel::actual ... ok

test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 55 filtered out; finished in 1.23s
";
    assert_eq!(
        parse_libtest_summary(libtest),
        Some(TestSummary {
            passed: 10,
            failed: 0,
            ignored: 0,
        })
    );
    let mimic = "test confined_ssh_git_protocols ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.41s\n";
    assert_eq!(
        parse_libtest_summary(mimic),
        Some(TestSummary {
            passed: 1,
            failed: 0,
            ignored: 0,
        })
    );
    assert_eq!(parse_libtest_summary("no summary here"), None);
}
