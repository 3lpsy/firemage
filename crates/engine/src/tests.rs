use crate::{Engine, Scope};
use firemage_config::Server;
use firemage_wire::{VmAction, VmSpec, VmState};
use serde_json::json;

fn spec(value: serde_json::Value) -> VmSpec {
    serde_json::from_value(value).unwrap()
}

#[test]
fn scope_follows_the_specs_and_selects_only_matching_checks() {
    let trusted = Scope::from_specs([&spec(
        json!({"name":"a","security":{"mode":"trusted"},"rootfs":{"kind":"local","path":"/srv/disk.ext4"}}),
    )]);
    assert_eq!(
        trusted,
        Scope {
            trusted: true,
            managed: true,
            local: true,
            ..Default::default()
        }
    );
    let jailed_net = Scope::from_specs([&spec(
        json!({"name":"b","network":{"network":"n","address":"10.0.0.2","mac":"02:00:00:00:00:01"},"egress_policy":"00000000-0000-4000-8000-000000000001"}),
    )]);
    assert!(jailed_net.jailed && jailed_net.network && jailed_net.egress && !jailed_net.local);
    let config = Server {
        allow_trusted_vms: Some(true),
        firecracker: Some("/usr/bin/env".into()),
        ..Default::default()
    };
    let checks = |scope: &Scope| -> Vec<String> {
        crate::report(&config, scope)
            .findings
            .into_iter()
            .map(|finding| finding.check)
            .collect()
    };
    // A trusted-only scope never asks for root, the jailer, cgroups or networking.
    for check in [
        "root",
        "jailer",
        "cgroup2",
        "net-admin",
        "egress",
        "trusted",
    ] {
        assert!(!checks(&trusted).contains(&check.to_owned()), "{check}");
    }
    let disabled = Server {
        allow_trusted_vms: None,
        ..config.clone()
    };
    assert!(
        crate::report(&disabled, &trusted)
            .findings
            .iter()
            .any(|f| f.check == "trusted")
    );
    // Custom VMM arguments make the host scope trusted-only.
    let custom = Server {
        firecracker_args: Some(vec!["stub.py".into()]),
        ..config.clone()
    };
    assert!(!Scope::host(&custom).jailed && Scope::host(&config).jailed);
}

/// Needs `mkfs.ext4`: the Job seed disk is built before the stub VMM exits on start.
#[tokio::test]
async fn open_is_exclusive_and_refresh_all_finalizes_a_finished_job() {
    let directory = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let kernel_dir = directory.path().join("kernels");
    std::fs::create_dir(&kernel_dir).unwrap();
    std::fs::write(kernel_dir.join("kernel"), b"kernel").unwrap();
    let config = Server {
        data_dir: Some(directory.path().into()),
        kernel_dir: Some(kernel_dir),
        asset_dir: Some(directory.path().join("assets")),
        firecracker: Some("/usr/bin/python3".into()),
        firecracker_args: Some(vec![format!(
            "{}/../runtime/tests/fixtures/oneshot_vmm.py",
            env!("CARGO_MANIFEST_DIR")
        )]),
        allow_trusted_vms: Some(true),
        ..Default::default()
    };
    let engine = Engine::open(config.clone()).await.unwrap();
    let error = Engine::open(config.clone())
        .await
        .err()
        .expect("second open must fail")
        .to_string();
    assert!(error.contains("another Firemage process"), "{error}");
    let owner = firemage_queries::ensure_direct_owner(&engine.runtime.db)
        .await
        .unwrap();
    let vm = engine
        .runtime
        .define(
            &owner.id,
            spec(json!({
                "name":"job", "kind":"job", "security":{"mode":"trusted"},
                "kernel":{"kind":"kernel","name":"kernel"}
            })),
        )
        .await
        .unwrap();
    std::fs::create_dir_all(engine.runtime.directory(&vm.id)).unwrap();
    std::fs::write(
        engine.runtime.directory(&vm.id).join("rootfs.ext4"),
        b"disk",
    )
    .unwrap();
    engine
        .runtime
        .action(&owner.id, &vm.id, VmAction::start())
        .await
        .unwrap();
    let row = firemage_queries::vm(&engine.runtime.db, &owner.id, &vm.id)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while std::fs::read_to_string(format!("/proc/{}/stat", row.pid.unwrap()))
            .is_ok_and(|stat| !stat.rsplit_once(") ").unwrap().1.starts_with("Z "))
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    engine.refresh_all().await;
    let vm = engine
        .runtime
        .action(&owner.id, &vm.id, VmAction::Refresh)
        .await
        .unwrap();
    assert_eq!(vm.state, VmState::Stopped);
    let runs = engine.runtime.runs(&owner.id, &vm.id).await.unwrap().runs;
    assert_eq!(runs.len(), 1);
    assert!(runs[0].state.is_terminal() && runs[0].finished_at.is_some());
    drop(engine);
    Engine::open(config).await.unwrap();
}

#[test]
fn reduced_extraction_isolation_is_a_warning() {
    use firemage_wire::{ExtractionIsolation, FindingSeverity};
    let report = crate::preflight::report(
        &Server {
            extraction_isolation: Some(ExtractionIsolation::None),
            firecracker: Some("/usr/bin/env".into()),
            ..Default::default()
        },
        &Scope::default(),
    );
    let findings: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.check == "extraction")
        .collect();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].severity, FindingSeverity::Warn);
    assert!(
        findings[0].message.contains("none"),
        "{}",
        findings[0].message
    );
    // At `full` the only possible finding is a missing host tool.
    let report = crate::preflight::report(
        &Server {
            firecracker: Some("/usr/bin/env".into()),
            ..Default::default()
        },
        &Scope::default(),
    );
    let tools = [
        ["/usr/bin/bwrap", "/bin/bwrap"],
        ["/usr/bin/ldd", "/bin/ldd"],
    ]
    .iter()
    .all(|paths| paths.iter().any(|p| std::path::Path::new(p).is_file()));
    let findings: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.check == "extraction")
        .collect();
    assert_eq!(findings.len(), usize::from(!tools));
}
