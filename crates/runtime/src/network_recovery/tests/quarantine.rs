use super::super::admission::{NIC_QUERY_ATTEMPTS, answered};
use super::super::grace::{ADMISSION_MISS_LIMIT, ADMISSION_MISS_SPAN};
use super::super::{QuarantineCause, Unanswered};
use crate::Runtime;
use firemage_wire::VmSpec;
use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};

struct Fixture {
    runtime: Runtime,
    row: firemage_orm::vms::Model,
    config: std::path::PathBuf,
    child: tokio::process::Child,
    _directory: tempfile::TempDir,
}

impl Fixture {
    /// A running trusted VM whose stand-in VMM reports the NIC Firemage owns.
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
            .await
            .unwrap()
            .id;
        let network = firemage_queries::insert_network(
            &db,
            &owner,
            "quarantine-network",
            json!({"name":"quarantine-network","subnet":"127.0.0.0/8","gateway":"127.0.0.1"})
                .to_string(),
        )
        .await
        .unwrap();
        let spec: VmSpec = serde_json::from_value(json!({
            "name":"quarantine-vm","security":{"mode":"trusted"},"network":{
                "network":network.id,"address":"127.0.0.37","mac":"02:00:00:00:00:37"}
        }))
        .unwrap();
        let socket = directory.path().join("vmm.sock");
        let row = firemage_queries::insert_vm(
            &db,
            &owner,
            &spec.name,
            serde_json::to_string(&spec).unwrap(),
            socket.to_str().unwrap().into(),
        )
        .await
        .unwrap();
        let config = directory.path().join("vmm.json");
        std::fs::write(
            &config,
            serde_json::to_vec(&json!({"network-interfaces":[{
                "iface_id":"eth0","host_dev_name":firemage_network::identifiers(&row.id).unwrap().0,
                "guest_mac":spec.network.as_ref().unwrap().mac().unwrap()}]}))
            .unwrap(),
        )
        .unwrap();
        let child = crate::vmm_fixture::spawn(&socket, &config).await;
        let pid = child.id().unwrap() as i32;
        firemage_queries::set_process(
            &db,
            &row.id,
            pid,
            firemage_runtime_process::identity(pid).unwrap(),
        )
        .await
        .unwrap();
        let row = firemage_queries::vm(&db, &owner, &row.id).await.unwrap();
        let row = firemage_queries::set_vm_state(&db, row, "running", None, Some(pid))
            .await
            .unwrap();
        let mut runtime = Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                allow_trusted_vms: Some(true),
                ..Default::default()
            },
        );
        runtime.routing_admission_fixture = true;
        Self {
            runtime,
            row,
            config,
            child,
            _directory: directory,
        }
    }

    /// The stand-in drops a `/vm/config` request it cannot serve, and still reports its state.
    fn stop_answering(&self) {
        std::fs::remove_file(&self.config).unwrap();
    }

    async fn pass(&self) -> firemage_orm::vms::Model {
        self.runtime
            .refresh_observed(self.row.clone())
            .await
            .unwrap()
    }

    fn marker(&self) -> Option<Vec<u8>> {
        std::fs::read(self.runtime.egress_pending(&self.row.id)).ok()
    }

    async fn close(mut self) {
        let _ = self.child.kill().await;
        self.child.wait().await.unwrap();
    }
}

fn unanswered() -> anyhow::Error {
    anyhow::anyhow!("no reply").context(Unanswered)
}

#[tokio::test]
async fn an_unanswered_request_is_repeated_and_a_reply_is_not() {
    let socket = tempfile::tempdir().unwrap().path().join("absent.sock");
    let fc = &firemage_firecracker::Firecracker::new(&socket).unwrap();
    let calls = AtomicU32::new(0);
    let error = answered("vm", || {
        calls.fetch_add(1, Ordering::SeqCst);
        fc.state()
    })
    .await
    .unwrap_err();
    assert_eq!(calls.swap(0, Ordering::SeqCst), NIC_QUERY_ATTEMPTS);
    assert_eq!(QuarantineCause::of(&error), QuarantineCause::Unproven);
    let late = answered("vm", || {
        let is_first = calls.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            if is_first {
                fc.state().await
            } else {
                Ok("Running".to_owned())
            }
        }
    })
    .await;
    assert_eq!(late.unwrap(), "Running");
    assert_eq!(calls.swap(0, Ordering::SeqCst), 2);
    let refused = answered("vm", || {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Err::<(), _>(anyhow::anyhow!("Firecracker HTTP 400")) }
    })
    .await
    .unwrap_err();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(QuarantineCause::of(&refused), QuarantineCause::Refuted);
}

#[tokio::test]
async fn an_unanswered_admission_keeps_the_network_until_its_grace_runs_out() {
    for by_age in [false, true] {
        let fixture = Fixture::new().await;
        fixture.stop_answering();
        let graced = if by_age { 1 } else { ADMISSION_MISS_LIMIT - 1 };
        for _ in 0..graced {
            let observed = fixture.pass().await;
            assert_eq!(observed.state, "running");
            assert_eq!(observed.error, None);
            assert_eq!(fixture.marker(), None);
        }
        if by_age {
            let misses = &fixture.runtime.vmm_tolerance.admissions;
            misses.backdate(&fixture.row.id, ADMISSION_MISS_SPAN);
        }
        let fenced = fixture.pass().await;
        let error = fenced.error.clone().unwrap();
        assert!(
            error.starts_with(
                "VM network recovery failed; access is quarantined: the VMM did not answer \
                 the NIC query: Firecracker socket request failed: "
            ),
            "{error}"
        );
        assert!(error.contains("reopens by itself"), "{error}");
        assert!(!error.contains("Repair the VM configuration"), "{error}");
        assert_eq!(
            fixture.marker().as_deref(),
            Some(QuarantineCause::Unproven.marker())
        );
        assert_eq!(
            fixture.runtime.quarantine_cause(&fenced),
            Some(QuarantineCause::Unproven)
        );
        fixture.close().await;
    }
}

#[tokio::test]
async fn a_refuted_or_explicit_admission_fences_at_once() {
    let fixture = Fixture::new().await;
    std::fs::write(&fixture.config, b"{\"network-interfaces\":[]}").unwrap();
    let fenced = fixture.pass().await;
    let error = fenced.error.clone().unwrap();
    assert!(
        error.contains("managed VMM NIC differs from the owned attachment"),
        "{error}"
    );
    assert!(error.contains("Repair the VM configuration"), "{error}");
    assert_eq!(fixture.marker().as_deref(), Some(b"".as_slice()));
    assert_eq!(
        fixture.runtime.quarantine_cause(&fenced),
        Some(QuarantineCause::Refuted)
    );
    fixture.close().await;

    // An action's refresh needs fresh proof, so it has no grace; its fence can still heal.
    let fixture = Fixture::new().await;
    fixture.stop_answering();
    let fenced = fixture.runtime.refresh(fixture.row.clone()).await.unwrap();
    assert_eq!(
        fixture.runtime.quarantine_cause(&fenced),
        Some(QuarantineCause::Unproven)
    );
    fixture.close().await;
}

#[tokio::test]
async fn a_busy_or_unreadable_host_is_graced_and_a_missing_target_fences_unproven() {
    use firemage_network::HostUnavailable;
    let fixture = Fixture::new().await;
    for kind in [HostUnavailable::Lock, HostUnavailable::Inspection] {
        let error = anyhow::anyhow!("host side").context(kind);
        assert_eq!(QuarantineCause::of(&error), QuarantineCause::Unproven);
        assert!(
            fixture
                .runtime
                .is_admission_grace_open(&fixture.row, &error)
        );
    }
    let missing = anyhow::Error::new(HostUnavailable::Target);
    assert_eq!(QuarantineCause::of(&missing), QuarantineCause::Unproven);
    assert!(
        !fixture
            .runtime
            .is_admission_grace_open(&fixture.row, &missing)
    );
    assert!(
        QuarantineCause::Unproven
            .message(&missing)
            .contains("once the host check passes")
    );
    fixture.close().await;
}

#[tokio::test]
async fn the_recorded_cause_survives_a_restart_and_never_weakens() {
    let fixture = Fixture::new().await;
    let (runtime, row) = (&fixture.runtime, &fixture.row);
    assert_eq!(runtime.quarantine_cause(row), None);
    assert_eq!(
        runtime.next_quarantine_cause(row, &unanswered()),
        QuarantineCause::Unproven
    );
    for cause in [QuarantineCause::Refuted, QuarantineCause::Unproven] {
        runtime
            .mark_egress_pending_as(&row.id, cause.marker())
            .unwrap();
        let restarted = Runtime::new(runtime.db.clone(), runtime.config.clone());
        assert_eq!(restarted.quarantine_cause(row), Some(cause));
        assert_eq!(restarted.next_quarantine_cause(row, &unanswered()), cause);
        assert_eq!(
            restarted.next_quarantine_cause(row, &anyhow::anyhow!("NIC differs")),
            QuarantineCause::Refuted
        );
    }
    // Another fence's error overrides a marker that fence could not rewrite.
    let mut other = row.clone();
    other.error = Some("Egress update failed: listener".into());
    assert_eq!(
        runtime.quarantine_cause(&other),
        Some(QuarantineCause::Refuted)
    );
    // A marker written before causes were recorded is empty, and so is every other fence's.
    runtime.mark_egress_pending(&row.id).unwrap();
    assert_eq!(
        runtime.quarantine_cause(row),
        Some(QuarantineCause::Refuted)
    );
    // An error whose marker could not be saved is pending without a cause.
    std::fs::remove_file(runtime.egress_pending(&row.id)).unwrap();
    let mut unmarked = row.clone();
    unmarked.error = Some(QuarantineCause::Unproven.message(&unanswered()));
    assert_eq!(
        runtime.quarantine_cause(&unmarked),
        Some(QuarantineCause::Refuted)
    );
    fixture.close().await;
}

#[tokio::test]
async fn a_proving_pass_offers_only_an_unproven_quarantine_to_the_repair() {
    for cause in [QuarantineCause::Unproven, QuarantineCause::Refuted] {
        let mut fixture = Fixture::new().await;
        let (owner, id) = (fixture.row.owner_id.clone(), fixture.row.id.clone());
        fixture
            .runtime
            .mark_egress_pending_as(&id, cause.marker())
            .unwrap();
        assert_eq!(fixture.pass().await.state, "running");
        assert!(
            fixture.marker().is_some(),
            "a pass alone reopened the network"
        );
        let tolerance = &fixture.runtime.vmm_tolerance;
        assert_eq!(
            tolerance.take_proven_quarantine(&id),
            cause == QuarantineCause::Unproven
        );
        // Even a stray note cannot make the repair touch a refuted quarantine.
        tolerance.note_proven_quarantine(&id);
        let healed = fixture
            .runtime
            .heal_proven_quarantine(&owner, &id)
            .await
            .unwrap();
        assert!(!healed, "no TAP exists here for a repair to reopen");
        if cause == QuarantineCause::Refuted {
            assert_eq!(fixture.marker().as_deref(), Some(b"".as_slice()));
            assert!(fixture.child.try_wait().unwrap().is_none());
        } else {
            // The repair ran and could not finish, which fails closed until an explicit Refresh.
            let row = firemage_queries::vm(&fixture.runtime.db, &owner, &id)
                .await
                .unwrap();
            assert_eq!(
                fixture.runtime.quarantine_cause(&row),
                Some(QuarantineCause::Refuted)
            );
        }
        fixture.close().await;
    }
}

#[tokio::test]
async fn only_a_catalog_update_of_this_vm_defers_the_repair() {
    for is_listed in [true, false] {
        let fixture = Fixture::new().await;
        let (runtime, row) = (&fixture.runtime, &fixture.row);
        let mut updated = row.clone();
        if !is_listed {
            updated.id = uuid::Uuid::new_v4().to_string();
        }
        runtime
            .begin_catalog_update(
                "network",
                &uuid::Uuid::new_v4().to_string(),
                &row.owner_id,
                String::new(),
                String::new(),
                &[updated],
            )
            .unwrap();
        runtime
            .mark_egress_pending_as(&row.id, QuarantineCause::Unproven.marker())
            .unwrap();
        runtime.vmm_tolerance.note_proven_quarantine(&row.id);
        let healed = runtime
            .heal_proven_quarantine(&row.owner_id, &row.id)
            .await
            .unwrap();
        assert!(!healed, "no TAP exists here for a repair to reopen");
        // Only a repair that ran and could not finish turns the cause refuted.
        let current = firemage_queries::vm(&runtime.db, &row.owner_id, &row.id)
            .await
            .unwrap();
        let expected = if is_listed {
            QuarantineCause::Unproven
        } else {
            QuarantineCause::Refuted
        };
        assert_eq!(runtime.quarantine_cause(&current), Some(expected));
        fixture.close().await;
    }
}

// A VMM that answers no probe keeps its network only through the admission grace, then is
// fenced with the healing cause while it keeps running.
#[tokio::test]
async fn an_unreadable_vmm_is_fenced_unproven_after_the_grace_and_keeps_running() {
    let mut fixture = Fixture::new().await;
    let row = fixture.row.clone();
    let pid = row.pid;
    fixture.row = firemage_queries::set_vm_state(&fixture.runtime.db, row, "unknown", None, pid)
        .await
        .unwrap();
    std::fs::remove_file(&fixture.row.socket).unwrap();
    for _ in 1..ADMISSION_MISS_LIMIT {
        let observed = fixture.pass().await;
        assert_eq!(observed.state, "unknown");
        assert_eq!(observed.error, None);
        assert_eq!(fixture.marker(), None);
    }
    let fenced = fixture.pass().await;
    assert_eq!(fenced.state, "unknown");
    let error = fenced.error.clone().unwrap();
    assert!(error.contains("the VMM state cannot be read"), "{error}");
    assert!(
        error.contains("reopens by itself once the VMM answers"),
        "{error}"
    );
    assert_eq!(
        fixture.runtime.quarantine_cause(&fenced),
        Some(QuarantineCause::Unproven)
    );
    assert!(
        fixture.child.try_wait().unwrap().is_none(),
        "the VMM was stopped"
    );
    let again = fixture
        .runtime
        .refresh_observed(fenced.clone())
        .await
        .unwrap();
    assert_eq!(again.error, fenced.error, "a fenced VM is fenced once");
    fixture.close().await;
}
