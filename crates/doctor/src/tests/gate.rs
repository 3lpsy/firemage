#![allow(unsafe_code)]
use crate::{
    Scope, Status,
    preflight::{
        Cgroup2, DataDir, Facts, JailFacts, LocalRoot, NetworkFacts, StorageFacts, VmmFacts, rules,
    },
};
use firemage_config::Server;
use firemage_wire::ExtractionIsolation;

/// A host where every gate check passes.
fn healthy() -> Facts {
    Facts {
        vmm: VmmFacts {
            is_kvm: true,
            firecracker: Ok("/usr/bin/firecracker".into()),
            firecracker_static: Ok(()),
            has_mkfs: true,
            has_debugfs: true,
            has_e2fsck: true,
            has_resize2fs: true,
            missing_extraction_tool: None,
        },
        jail: Some(JailFacts {
            is_root: true,
            jailer: Ok("/usr/bin/jailer".into()),
            range: Ok(()),
            data_dir: DataDir::Trusted,
            cgroup2: Cgroup2::Mounted {
                target: "/sys/fs/cgroup/firemage".into(),
                is_writable: true,
            },
        }),
        network: Some(NetworkFacts {
            is_net_admin: true,
            routing_lock: Some(Ok("protected fixture".into())),
            has_tun: true,
            has_ip: true,
            has_nft: true,
            is_net_raw: true,
            nflog: Ok(()),
            nft_log_group: Ok(()),
        }),
        storage: StorageFacts {
            sockets: Ok(()),
            is_egress_writable: Some(true),
            local_roots: Some(vec![LocalRoot {
                path: "/srv/disks".into(),
                metadata: Ok((true, 0)),
            }]),
        },
    }
}

fn every_scope() -> Scope {
    Scope {
        jailed: true,
        trusted: true,
        managed: true,
        network: true,
        managed_network: true,
        egress: true,
        local: true,
        monitoring: true,
        jail_file_size_mib: None,
    }
}

fn config() -> Server {
    Server {
        allow_trusted_vms: Some(true),
        data_dir: Some("/var/lib/firemage".into()),
        ..Default::default()
    }
}

fn findings(facts: &Facts, config: &Server, scope: &Scope) -> Vec<(&'static str, Status)> {
    rules(facts, config, scope)
        .into_iter()
        .filter(|check| check.is_finding())
        .map(|check| (check.id, check.status))
        .collect()
}

type Change = fn(&mut Facts, &mut Server, &mut Scope);

fn jail(facts: &mut Facts) -> &mut JailFacts {
    facts.jail.as_mut().unwrap()
}
fn network(facts: &mut Facts) -> &mut NetworkFacts {
    facts.network.as_mut().unwrap()
}

/// Pins every direct-mode gate finding: one changed fact (or scope) gives exactly one
/// (id, severity). `vm start` and `apply` refuse on Fail, so these must not drift.
#[test]
fn every_gate_finding_keeps_its_id_and_severity() {
    use Status::{Fail, Warn};
    let cases: &[(&str, Change, &str, Status)] = &[
        ("kvm", |f, _, _| f.vmm.is_kvm = false, "kvm", Fail),
        (
            "custom vmm kvm",
            |f, c, _| {
                f.vmm.is_kvm = false;
                c.firecracker_args = Some(vec!["vmm.py".into()]);
            },
            "kvm",
            Warn,
        ),
        (
            "firecracker",
            |f, _, _| f.vmm.firecracker = Err("missing".into()),
            "firecracker",
            Fail,
        ),
        (
            "firecracker name",
            |f, _, _| f.vmm.firecracker = Ok("/usr/bin/fc".into()),
            "firecracker",
            Fail,
        ),
        (
            "firecracker dynamic",
            |f, _, _| f.vmm.firecracker_static = Err("dynamically linked".into()),
            "firecracker",
            Fail,
        ),
        (
            "mkfs managed",
            |f, _, _| f.vmm.has_mkfs = false,
            "mkfs.ext4",
            Fail,
        ),
        (
            "mkfs unmanaged",
            |f, _, s| {
                f.vmm.has_mkfs = false;
                s.managed = false;
            },
            "mkfs.ext4",
            Warn,
        ),
        (
            "debugfs managed",
            |f, _, _| f.vmm.has_debugfs = false,
            "debugfs",
            Fail,
        ),
        (
            "debugfs unmanaged",
            |f, _, s| {
                f.vmm.has_debugfs = false;
                s.managed = false;
            },
            "debugfs",
            Warn,
        ),
        (
            "extraction tool",
            |f, _, _| f.vmm.missing_extraction_tool = Some("ldd"),
            "extraction",
            Warn,
        ),
        (
            "extraction none",
            |_, c, _| c.extraction_isolation = Some(ExtractionIsolation::None),
            "extraction",
            Warn,
        ),
        ("root", |f, _, _| jail(f).is_root = false, "root", Fail),
        (
            "jailer",
            |f, _, _| jail(f).jailer = Err("missing".into()),
            "jailer",
            Fail,
        ),
        (
            "range",
            |f, _, _| jail(f).range = Err("overlaps".into()),
            "jailer-range",
            Fail,
        ),
        (
            "fsize",
            |_, _, s| s.jail_file_size_mib = Some(64),
            "jailer-fsize",
            Warn,
        ),
        (
            "data-dir untrusted",
            |f, _, _| jail(f).data_dir = DataDir::Untrusted("mode".into()),
            "data-dir",
            Fail,
        ),
        (
            "data-dir ancestry",
            |f, _, _| jail(f).data_dir = DataDir::Missing(Err("mode".into())),
            "data-dir",
            Fail,
        ),
        (
            "data-dir missing",
            |f, _, _| jail(f).data_dir = DataDir::Missing(Ok(())),
            "data-dir",
            Warn,
        ),
        (
            "data-dir relative",
            |_, c, _| c.data_dir = Some("data".into()),
            "data-dir",
            Warn,
        ),
        (
            "cgroup2 unmounted",
            |f, _, _| jail(f).cgroup2 = Cgroup2::Unmounted,
            "cgroup2",
            Fail,
        ),
        (
            "cgroup2 read-only",
            |f, _, _| {
                jail(f).cgroup2 = Cgroup2::Mounted {
                    target: "/sys/fs/cgroup".into(),
                    is_writable: false,
                }
            },
            "cgroup2",
            Fail,
        ),
        (
            "net-admin",
            |f, _, _| network(f).is_net_admin = false,
            "net-admin",
            Fail,
        ),
        (
            "routing lock",
            |f, _, _| network(f).routing_lock = Some(Err("unsafe inode".into())),
            "network-routing-lock",
            Fail,
        ),
        ("tun", |f, _, _| network(f).has_tun = false, "tun", Fail),
        ("ip", |f, _, _| network(f).has_ip = false, "ip", Fail),
        ("nft", |f, _, _| network(f).has_nft = false, "nft", Fail),
        (
            "net-raw",
            |f, _, _| network(f).is_net_raw = false,
            "net-raw",
            Fail,
        ),
        (
            "net-raw unmonitored",
            |f, _, s| {
                network(f).is_net_raw = false;
                s.monitoring = false;
            },
            "net-raw",
            Warn,
        ),
        (
            "nflog",
            |f, _, _| network(f).nflog = Err("denied".into()),
            "nflog",
            Fail,
        ),
        (
            "nflog unmonitored",
            |f, _, s| {
                network(f).nflog = Err("denied".into());
                s.monitoring = false;
            },
            "nflog",
            Warn,
        ),
        (
            "log group",
            |f, _, _| network(f).nft_log_group = Err("no".into()),
            "nft-log-group",
            Fail,
        ),
        (
            "log group unmonitored",
            |f, _, s| {
                network(f).nft_log_group = Err("no".into());
                s.monitoring = false;
            },
            "nft-log-group",
            Warn,
        ),
        (
            "sockets",
            |f, _, _| f.storage.sockets = Err("deep".into()),
            "sockets",
            Fail,
        ),
        (
            "egress",
            |f, _, _| f.storage.is_egress_writable = Some(false),
            "egress",
            Fail,
        ),
        (
            "trusted",
            |_, c, _| c.allow_trusted_vms = None,
            "trusted",
            Fail,
        ),
        (
            "no local roots",
            |f, _, _| f.storage.local_roots = Some(Vec::new()),
            "local-roots",
            Fail,
        ),
        (
            "local root file",
            |f, _, _| f.storage.local_roots.as_mut().unwrap()[0].metadata = Ok((false, 0)),
            "local-roots",
            Fail,
        ),
        (
            "local root owner",
            |f, _, _| f.storage.local_roots.as_mut().unwrap()[0].metadata = Ok((true, 1000)),
            "local-roots",
            Fail,
        ),
        (
            "local root error",
            |f, _, _| f.storage.local_roots.as_mut().unwrap()[0].metadata = Err("gone".into()),
            "local-roots",
            Fail,
        ),
    ];
    assert_eq!(findings(&healthy(), &config(), &every_scope()), []);
    for (name, change, id, status) in cases {
        let (mut facts, mut config, mut scope) = (healthy(), config(), every_scope());
        change(&mut facts, &mut config, &mut scope);
        assert_eq!(
            findings(&facts, &config, &scope),
            [(*id, *status)],
            "{name}"
        );
    }
}

/// A dynamically linked Firecracker only fails the row when jailed VMs are in scope.
#[test]
fn dynamic_firecracker_is_fine_for_trusted_vms() {
    let mut facts = healthy();
    facts.vmm.firecracker_static = Err("dynamically linked".into());
    let scope = Scope {
        jailed: false,
        ..every_scope()
    };
    assert_eq!(findings(&facts, &config(), &scope), []);
}

/// Out-of-scope checks are skip rows even when their facts would fail, and an unjailed
/// local root may belong to anyone.
#[test]
fn out_of_scope_rules_skip() {
    let mut facts = healthy();
    jail(&mut facts).is_root = false;
    network(&mut facts).has_tun = false;
    facts.storage.is_egress_writable = Some(false);
    facts.storage.local_roots.as_mut().unwrap()[0].metadata = Ok((true, 1000));
    let scope = Scope {
        managed: true,
        local: true,
        ..Default::default()
    };
    let checks = rules(&facts, &Server::default(), &scope);
    for id in [
        "root",
        "jailer",
        "jailer-range",
        "jailer-fsize",
        "data-dir",
        "cgroup2",
        "net-admin",
        "tun",
        "ip",
        "nft",
        "net-raw",
        "nflog",
        "nft-log-group",
        "egress",
        "trusted",
    ] {
        let row = checks.iter().find(|check| check.id == id).expect(id);
        assert_eq!(row.status, Status::Skip, "{id}");
    }
    assert!(checks.iter().all(|check| !check.is_finding()), "{checks:?}");
}

/// A trusted-only scope never gathers or reports root, the jailer, cgroups or networking.
#[test]
fn report_gathers_only_the_scope() {
    let config = Server {
        allow_trusted_vms: Some(true),
        firecracker: Some("/usr/bin/env".into()),
        ..Default::default()
    };
    let trusted = Scope {
        trusted: true,
        managed: true,
        ..Default::default()
    };
    let ids: Vec<_> = crate::report(&config, &trusted)
        .findings
        .into_iter()
        .map(|finding| finding.id)
        .collect();
    for id in [
        "root",
        "jailer",
        "jailer-range",
        "cgroup2",
        "net-admin",
        "tun",
        "ip",
        "nft",
        "egress",
        "trusted",
    ] {
        assert!(!ids.contains(&id), "{id}");
    }
    let disabled = Server {
        allow_trusted_vms: None,
        ..config
    };
    let report = crate::report(&disabled, &trusted);
    assert!(report.is_failing());
    assert_eq!(
        report
            .host_findings()
            .iter()
            .filter(|f| f.check == "trusted")
            .count(),
        1
    );
}

/// The egress check creates nothing, and a missing data directory reports its nearest
/// existing ancestor's trust instead of a bare ENOENT.
#[test]
fn storage_and_data_dir_facts_never_create_anything() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let config = Server {
        data_dir: Some(data.clone()),
        ..Default::default()
    };
    let scope = Scope {
        egress: true,
        ..Default::default()
    };
    let facts = StorageFacts::gather(&config, &scope);
    assert_eq!(facts.is_egress_writable, Some(true));
    assert!(!data.exists());
    let DataDir::Missing(ancestor) = crate::preflight::directory_trust(&data.join("leaf")) else {
        panic!("missing data directory");
    };
    // A tempdir is never root-owned with protected ancestors unless root made it so.
    if unsafe { libc::geteuid() } != 0 {
        let error = ancestor.unwrap_err();
        assert!(error.contains("root-owned"), "{error}");
    }
    assert!(!data.exists());
}

#[test]
fn routing_lock_is_required_only_for_managed_networks() {
    let mut facts = healthy();
    network(&mut facts).routing_lock = Some(Err("/run/firemage-network/lock.fixture".into()));
    let mut scope = every_scope();
    scope.managed_network = false;
    assert!(
        rules(&facts, &config(), &scope)
            .iter()
            .any(|check| check.id == "network-routing-lock" && check.status == Status::Skip)
    );
    scope.managed_network = true;
    let rows = rules(&facts, &config(), &scope);
    let finding = rows
        .iter()
        .find(|check| check.id == "network-routing-lock")
        .unwrap();
    assert_eq!(finding.status, Status::Fail);
    assert!(finding.message.contains("lock.fixture"));
}
