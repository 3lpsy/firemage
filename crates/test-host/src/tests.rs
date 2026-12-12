use crate::{
    guest,
    host::IdRange,
    lane::{Outcome, Request, Results},
};
use serde_json::json;
use std::{path::Path, process::Command, time::Duration};

const KNOWN: &[&str] = &["boot", "network"];

fn request(inventory: &str) -> String {
    format!(
        r#"{{"schema":1,"bundle_root":"/work/b","work_root":"/work/s","results_path":"/work/s/results.json","inventory":{inventory}}}"#
    )
}

#[test]
fn requests_name_distinct_known_cases_under_plain_paths() {
    assert!(Request::parse(request(r#"["boot","network"]"#).as_bytes(), KNOWN).is_ok());
    for inventory in [r#"[]"#, r#"["boot","boot"]"#, r#"["usb"]"#] {
        assert!(
            Request::parse(request(inventory).as_bytes(), KNOWN).is_err(),
            "{inventory}"
        );
    }
    let outside = request(r#"["boot"]"#).replace("/work/s/results.json", "/work/results.json");
    assert!(Request::parse(outside.as_bytes(), KNOWN).is_err());
    let dotted = request(r#"["boot"]"#).replace("/work/b", "/work/../b");
    assert!(Request::parse(dotted.as_bytes(), KNOWN).is_err());
    let extra = request(r#"["boot"]"#).replace("\"schema\":1", "\"schema\":1,\"extra\":0");
    assert!(Request::parse(extra.as_bytes(), KNOWN).is_err());
}

#[test]
fn results_fail_unreported_or_uncleaned_cases_and_an_unclean_host() {
    let inventory = vec!["boot".to_owned(), "network".to_owned()];
    let passed = Outcome {
        is_passed: true,
        is_cleaned: true,
    };
    let all = [("boot".to_owned(), passed), ("network".to_owned(), passed)];
    assert!(Results::new(&inventory, &all, true).is_success());
    assert!(!Results::new(&inventory, &all, false).is_success());
    assert!(!Results::new(&inventory, &all[..1], true).is_success());
    let leaked = [
        ("boot".to_owned(), passed),
        (
            "network".to_owned(),
            Outcome {
                is_passed: true,
                is_cleaned: false,
            },
        ),
    ];
    let results = Results::new(&inventory, &leaked, true);
    assert_eq!(
        serde_json::to_value(&results).unwrap(),
        json!({"schema":1,"cases":[{"id":"boot","status":"passed"},{"id":"network","status":"failed"}],"is_cleanup_complete":false})
    );
}

#[test]
fn identity_ranges_skip_accounts_groups_and_subordinate_ranges() {
    let empty = IdRange::first_free(&[], 1024).unwrap();
    assert_eq!(empty.base, 1_000_000);
    let occupied = [(1_000_000, 1_000_001), (1_001_024, 1_066_560)];
    let range = IdRange::first_free(&occupied, 1024).unwrap();
    assert_eq!(range.base, 1_066_560);
    let lines = "root:x:0:0::/root:/bin/bash\n# comment\nnobody:x:65534:65534::/:/sbin/nologin\n";
    assert_eq!(
        crate::host::occupied_ranges(lines, false),
        [(0, 1), (65534, 65535)]
    );
    assert_eq!(
        crate::host::occupied_ranges("runner:100000:65536\n", true),
        [(100_000, 165_536)]
    );
    let slot0 = empty.slice(0, 64).unwrap();
    let slot1 = empty.slice(1, 64).unwrap();
    assert_eq!(
        slot0,
        IdRange {
            base: 1_000_000,
            count: 64
        }
    );
    assert_eq!(
        slot1,
        IdRange {
            base: 1_000_064,
            count: 64
        }
    );
    assert!(empty.slice(15, 64).is_ok());
    assert!(empty.slice(16, 64).is_err());
}

#[test]
fn bounded_commands_report_failures_and_time_out() {
    let mut fails = Command::new("sh");
    fails.args(["-c", "echo fixture-error >&2; exit 3"]);
    let error = crate::process::checked(&mut fails, Duration::from_secs(10)).unwrap_err();
    assert!(error.to_string().contains("fixture-error"), "{error}");
    let mut sleeps = Command::new("sleep");
    sleeps.arg("30");
    assert!(crate::process::output(&mut sleeps, Duration::from_millis(200)).is_err());
}

#[test]
fn definitions_run_the_seed_script_on_the_shared_root_filesystem() {
    let definition = guest::definition("probe", "echo ok\n", Path::new("/var/lib/x/rootfs.ext4"));
    assert_eq!(definition["boot_args"], guest::BOOT_ARGS);
    assert_eq!(definition["files"][0]["path"], "run.sh");
    let merged = guest::merged(definition, json!({"memory_mib": 256, "kind": "persistent"}));
    assert_eq!(merged["memory_mib"], 256);
    assert_eq!(merged["kind"], "persistent");
    assert_eq!(merged["rootfs"]["path"], "/var/lib/x/rootfs.ext4");
    assert!(guest::INIT.starts_with("#!/bin/sh"));
}

#[test]
fn certificates_name_their_addresses() {
    let issued = crate::tls::self_signed(&["127.0.0.1", "localhost"]).unwrap();
    assert!(
        issued
            .certificate_pem
            .starts_with("-----BEGIN CERTIFICATE-----")
    );
    assert!(issued.key_pem.contains("PRIVATE KEY"));
    let authority = crate::tls::Authority::new("fixture CA").unwrap();
    let client = authority.issue(&["client.test"], true).unwrap();
    assert_ne!(client.certificate_pem, authority.certificate_pem());
}

#[test]
fn stat_lines_name_the_command_state_and_parent() {
    let line = "1799 (fire) cracker) Z 1 1799 0 0 -1 4194560";
    assert_eq!(
        crate::cleanup::stat_fields(line),
        Some(("fire) cracker".into(), "Z".into(), 1))
    );
    assert_eq!(crate::cleanup::stat_fields("1799 fire"), None);
    assert!(crate::cleanup::is_exited_state("Z") && crate::cleanup::is_exited_state("X"));
    assert!(
        !["R", "S", "D", "T"]
            .into_iter()
            .any(crate::cleanup::is_exited_state)
    );
}

#[test]
fn only_gone_or_zombie_processes_count_as_exited() {
    let mut child = Command::new("true").spawn().unwrap();
    let pid = child.id();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !crate::cleanup::is_exited(pid) {
        assert!(
            std::time::Instant::now() < deadline,
            "the child never became a zombie"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait().unwrap();
    assert!(crate::cleanup::is_exited(pid));
    assert!(!crate::cleanup::is_exited(std::process::id()));
}

#[test]
fn pty_child_runs_interactive_shell_and_delivers_window_resizes() {
    let mut command = Command::new("/bin/sh");
    command.arg("-i");
    let mut pty = crate::session::PtyChild::spawn(&mut command, 24, 80).unwrap();
    pty.write_all(b"printf 'INITIAL_%s:%s\\n' SIZE \"$(stty size)\"\n")
        .unwrap();
    pty.wait_for("INITIAL_SIZE:24 80", Duration::from_secs(10))
        .unwrap();
    pty.resize(40, 120).unwrap();
    pty.write_all(b"printf 'RESIZED_%s:%s\\n' SIZE \"$(stty size)\"\nexit 0\n")
        .unwrap();
    pty.wait_for("RESIZED_SIZE:40 120", Duration::from_secs(10))
        .unwrap();
    let status = pty.wait_exit(Duration::from_secs(10)).unwrap();
    assert!(status.success(), "output: {}", pty.output());
}
