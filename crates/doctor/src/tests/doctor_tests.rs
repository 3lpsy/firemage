use crate::{CATALOG, Check, Source, Status, binaries, cgroups, hardware, paths, tools};
use firemage_config::{
    HardwareBluetooth, HardwareHost, MountRootGrant, Server, ServiceMapHostPolicy,
};
use firemage_wire::ServiceWorkerLimits;
use std::path::{Path, PathBuf};

fn server(path: &Path, explicit: bool) -> Source {
    Source::Server {
        path: path.into(),
        explicit,
        flags: Box::default(),
    }
}

fn row(checks: &[Check], id: &str) -> Check {
    checks
        .iter()
        .find(|check| check.id == id)
        .expect(id)
        .clone()
}

/// One row per catalog id in catalog order; ok, warn, fail and skip are lowercase JSON and
/// `fix` appears only when set. Custom VMM arguments keep version probes from running.
#[tokio::test]
async fn a_full_run_reports_every_check_once() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let data = directory.path().join("data");
    std::fs::write(
        &path,
        format!(
            "[server]\ndata_dir = \"{}\"\nlisten = \"127.0.0.1:0\"\nfirecracker = \"/usr/bin/env\"\nfirecracker_args = [\"vmm.py\"]\n",
            data.display()
        ),
    )
    .unwrap();
    let report = crate::run(server(&path, true)).await;
    let ids: Vec<_> = report.checks.iter().map(|check| check.id).collect();
    let catalog: Vec<_> = CATALOG.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, catalog);
    assert_eq!(row(&report.checks, "config").status, Status::Ok);
    assert_eq!(row(&report.checks, "listen").status, Status::Ok);
    let summary = &report.summary;
    assert_eq!(
        summary.ok + summary.warn + summary.fail + summary.skip,
        ids.len()
    );
    assert_eq!(report.is_failing(false), summary.fail > 0);
    assert_eq!(report.source.kind, "server");
    let json = serde_json::to_value(&report).unwrap();
    let rows = json["checks"].as_array().unwrap();
    assert!(rows.iter().all(|row| {
        let status = row["status"].as_str().unwrap();
        ["ok", "warn", "fail", "skip"].contains(&status)
            && (row.get("fix").is_none() || status == "warn" || status == "fail")
    }));
}

#[tokio::test]
async fn config_errors_never_print_values() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    for (text, expected) in [
        (
            "[server]\noidc_client_secret = 123456789\n",
            "line 2, column 22: invalid type",
        ),
        ("[server]\nsession_ttl = \"hunter2-secret\"\n", "line 2"),
        ("[server]\noidc_client_secret = hunter2-secret\n", "line 2"),
        (
            "[server]\nlisten_addr = \"hunter2-secret\"\n",
            "unknown field `listen_addr`",
        ),
    ] {
        std::fs::write(&path, text).unwrap();
        let report = crate::run(server(&path, true)).await;
        let config = row(&report.checks, "config");
        assert_eq!(config.status, Status::Fail, "{text}");
        assert!(config.message.contains(expected), "{}", config.message);
        let printed = serde_json::to_string(&report).unwrap();
        assert!(
            !printed.contains("123456789") && !printed.contains("hunter2"),
            "{printed}"
        );
    }
    let missing = crate::run(server(&directory.path().join("absent.toml"), true)).await;
    assert_eq!(row(&missing.checks, "config").status, Status::Fail);
    let implicit = crate::run(server(&directory.path().join("absent.toml"), false)).await;
    assert_eq!(row(&implicit.checks, "config").status, Status::Ok);
    assert_eq!(row(&implicit.checks, "config-file").status, Status::Skip);
}

/// Direct form problems are rows: no data directory, or one without firemage.toml.
#[tokio::test]
async fn direct_form_never_fails_before_reporting() {
    let report = crate::run(Source::Direct {
        flags: Box::default(),
    })
    .await;
    assert!(row(&report.checks, "config").message.contains("-d DIR"));
    let directory = tempfile::tempdir().unwrap();
    let report = crate::run(Source::Direct {
        flags: Box::new(Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        }),
    })
    .await;
    let config = row(&report.checks, "config");
    assert!(config.message.contains("init"), "{}", config.message);
    assert_eq!(report.source.kind, "direct");
    assert_eq!(row(&report.checks, "listen").status, Status::Skip);
    assert_eq!(row(&report.checks, "config-file").status, Status::Skip);
    assert_eq!(
        report.data_dir,
        std::fs::canonicalize(directory.path()).unwrap()
    );
}

#[test]
fn versions_warn_off_the_tested_minor_and_on_a_jailer_mismatch() {
    let output = "Firecracker v1.17.0\n\nSupported snapshot data format versions: v1.0.0\n";
    assert_eq!(binaries::parse_version(output).as_deref(), Some("1.17.0"));
    assert_eq!(
        binaries::parse_version("Jailer v1.16.2").as_deref(),
        Some("1.16.2")
    );
    assert_eq!(binaries::parse_version("usage: firecracker"), None);
    let path = Path::new("/usr/bin/firecracker");
    let status = |version| binaries::firecracker_check(path, version).status;
    assert_eq!(status(Ok("1.17.1")), Status::Ok);
    assert_eq!(status(Ok("1.18.0")), Status::Warn);
    assert_eq!(status(Err("timed out")), Status::Warn);
    let old = binaries::firecracker_check(path, Ok("1.16.1"));
    assert!(old.status == Status::Warn && old.message.contains("pause and resume"));
    let jailer = Path::new("/usr/bin/jailer");
    let mismatch = binaries::jailer_check(jailer, Ok("1.17.0"), Some("1.17.1"));
    assert_eq!(mismatch.status, Status::Warn);
    assert_eq!(
        binaries::jailer_check(jailer, Ok("1.17.1"), Some("1.17.1")).status,
        Status::Ok
    );
}

#[test]
fn root_controllers_need_cpu_memory_and_pids() {
    let ready = cgroups::controllers_row("cpuset cpu io memory hugetlb pids rdma misc\n");
    assert_eq!(ready.status, Status::Ok);
    let missing = cgroups::controllers_row("cpuset cpu io memory\n");
    assert_eq!(missing.status, Status::Fail);
    assert!(
        missing.message.starts_with("pids missing"),
        "{}",
        missing.message
    );
    let disabled = cgroups::service_map(&Server::default());
    assert_eq!(disabled.status, Status::Skip);
}

/// Workers use a set parent even when `require_cgroup` is off, so only a missing one skips.
#[test]
fn the_service_map_parent_is_planned_whenever_workers_use_one() {
    let policy = |parent: Option<&str>| Server {
        service_map_policy: Some(ServiceMapHostPolicy {
            enabled: true,
            worker_limits: ServiceWorkerLimits {
                require_cgroup: false,
                cgroup_parent: parent.map(Into::into),
                ..Default::default()
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(cgroups::service_map(&policy(None)).status, Status::Skip);
    let planned = cgroups::service_map(&policy(Some("/sys/fs/cgroup/firemage-doctor-test")));
    assert_ne!(planned.status, Status::Skip, "{}", planned.message);
}

/// A fresh `direct init` has no catalog directories yet; only an untrusted parent is a risk.
#[test]
fn catalog_directories_may_be_missing_under_a_protected_parent() {
    use std::os::unix::fs::PermissionsExt;
    let missing = paths::directory("kernel-dir", Path::new("/nonexistent-firemage/kernels"));
    assert_eq!(missing.status, Status::Ok, "{}", missing.message);
    let open = tempfile::tempdir().unwrap();
    std::fs::set_permissions(open.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let untrusted = paths::directory("kernel-dir", &open.path().join("kernels"));
    assert_eq!(untrusted.status, Status::Warn, "{}", untrusted.message);
    assert!(!open.path().join("kernels").exists());
}

#[test]
fn oci_cache_row_skips_a_missing_cache_and_warns_above_the_cap() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path().join("oci-cache");
    assert_eq!(paths::oci_cache(&cache, 10).status, Status::Skip);
    assert!(!cache.exists());
    let blobs = cache.join("blobs/sha256");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::write(blobs.join("a".repeat(64)), [0; 8]).unwrap();
    std::fs::write(blobs.join(".import-partial"), [0; 64]).unwrap();
    let within = paths::oci_cache(&cache, 8);
    assert_eq!(within.status, Status::Ok, "{}", within.message);
    assert!(within.message.ends_with("in 1 blobs"), "{}", within.message);
    let above = paths::oci_cache(&cache, 7);
    assert_eq!(above.status, Status::Warn, "{}", above.message);
    assert!(above.fix.unwrap().contains("image-cache prune"));
}

#[test]
fn worker_tools_and_dbus_follow_the_configuration() {
    assert_eq!(tools::worker_sandbox(false, |_| false).status, Status::Skip);
    assert_eq!(tools::worker_sandbox(true, |_| true).status, Status::Ok);
    let missing = tools::worker_sandbox(true, |path| path != "/usr/bin/ldd");
    assert_eq!(missing.status, Status::Fail);
    assert!(
        missing.message.starts_with("/usr/bin/ldd is missing"),
        "{}",
        missing.message
    );
    assert_eq!(tools::dbus_daemon(false, false).status, Status::Skip);
    assert_eq!(tools::dbus_daemon(true, false).status, Status::Fail);
}

#[test]
fn mount_roots_match_their_grants() {
    let grant = |path: &str| MountRootGrant {
        path: path.into(),
        uid: 2000,
        gid: 2000,
    };
    let owner = |path: &Path| match path.to_str() {
        Some("/srv/ok") => Ok((2000, 2000)),
        Some("/srv/other") => Ok((0, 0)),
        _ => Err(std::io::ErrorKind::NotFound.into()),
    };
    assert_eq!(paths::mount_roots(&[], owner).status, Status::Skip);
    assert_eq!(
        paths::mount_roots(&[grant("/srv/ok")], owner).status,
        Status::Ok
    );
    let roots = [grant("/srv/ok"), grant("/srv/other"), grant("/srv/gone")];
    let check = paths::mount_roots(&roots, owner);
    assert_eq!(check.status, Status::Warn);
    assert_eq!(
        check.message,
        "/srv/other is owned by 0:0, its grant names 2000:2000; /srv/gone is missing"
    );
}

#[test]
fn hardware_identity_fails_only_for_bluetooth() {
    let mut host = HardwareHost {
        uid: 900,
        gid: 900,
        raw_usb: None,
        usbmuxd: None,
        bluetooth: None,
    };
    let passwd = "root:x:0:0::/root:/bin/sh\nhw:x:900:900::/:/sbin/nologin\n";
    assert_eq!(
        hardware::identity_row(&host, passwd, "hw:x:900:\n").status,
        Status::Ok
    );
    assert_eq!(
        hardware::identity_row(&host, passwd, "hw:x:901:\n").status,
        Status::Warn
    );
    host.bluetooth = Some(HardwareBluetooth {
        socket: PathBuf::from("/run/dbus/system_bus_socket"),
        peer_uid: None,
        adapters: None,
    });
    let check = hardware::identity_row(&host, passwd, "hw:x:901:\n");
    assert_eq!(check.status, Status::Fail);
    assert_eq!(check.message, "gid 900 has no /etc/group entry");
}
