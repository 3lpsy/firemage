use super::super::setup::consume_reset;
use super::*;
use crate::guest_control::MountRunIdentity;
use firemage_guest_control_protocol::Binding;
use firemage_mount_types::{GuestAttachmentConfig, MountRunPhase};

async fn work() -> Work {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_value(serde_json::json!({"name":"reset"})).unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        &spec.name,
        serde_json::to_string(&spec).unwrap(),
        "/unused.sock".into(),
    )
    .await
    .unwrap();
    let config: GuestAttachmentConfig = serde_json::from_value(serde_json::json!({"attachment":{"mount_id":"project","guest_path":"/workspace"},"limits":{},"ignore":[]})).unwrap();
    Work {
        row,
        spec,
        run: MountRunIdentity {
            run_token: uuid::Uuid::new_v4().to_string(),
            phase: MountRunPhase::Preparing,
            control_version: 2,
            boot_bindings: vec![],
            current_bindings: vec![],
            pid: std::process::id() as i32,
            process_start: "current".into(),
        },
        binding: Binding {
            generation: 1,
            config,
        },
        restore: false,
        reset_baseline: true,
        blocking: false,
        deadline: None,
        allow_stopping: false,
        request: "first".into(),
        cancelled: Default::default(),
    }
}

#[tokio::test]
async fn reset_acknowledgement_survives_downstream_failure_and_queued_replacement() {
    let mut old = work().await;
    let mut first = Entry::new(old.clone());
    first.queued = true;
    let mut forced = old.clone();
    forced.request = "forced".into();
    forced.cancelled = Default::default();
    forced.blocking = true;
    forced.deadline = Some(Instant::now() + Duration::from_secs(5));
    let replacement = Entry::replacement(forced.clone(), Some(&first));
    assert!(replacement.queued && replacement.work.reset_baseline);
    let mut entries = BTreeMap::from([("project".into(), replacement)]);
    let (acknowledge, pending) = tokio::sync::oneshot::channel();
    let mut failure = Box::pin(async {
        consume_reset(&mut old, async {
            pending.await.map_err(anyhow::Error::from)?
        })
        .await?;
        Err::<(), _>(anyhow::anyhow!(
            "attachment failed after acknowledged reset"
        ))
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(20), failure.as_mut())
            .await
            .is_err()
    );
    assert!(entries["project"].queued);
    acknowledge.send(Ok(())).unwrap();
    assert!(failure.await.is_err());
    assert!(!old.reset_baseline);
    assert!(finish_admission(&mut entries, &old).is_none());
    let entry = &entries["project"];
    assert!(!entry.queued && !entry.work.reset_baseline);
    assert_eq!(entry.work.request, "forced");
    assert!(entry.active.is_none());
    let next = Entry::replacement(forced, Some(entry));
    assert!(!next.work.reset_baseline && !next.queued);
}

#[tokio::test]
async fn failed_and_foreign_reset_preserve_consumption_while_cancellation_refuses_adoption() {
    let mut current = work().await;
    assert!(
        consume_reset(&mut current, async {
            anyhow::bail!("Forget not acknowledged")
        })
        .await
        .is_err()
    );
    assert!(current.reset_baseline);
    let mut entries = BTreeMap::from([("project".into(), Entry::new(current.clone()))]);
    entries.get_mut("project").unwrap().queued = true;
    for change_run in [false, true] {
        let mut other = current.clone();
        if change_run {
            other.run.run_token = uuid::Uuid::new_v4().to_string();
        } else {
            other.binding.generation += 1;
        }
        other.reset_baseline = false;
        assert!(finish_admission(&mut entries, &other).is_none());
        assert!(entries["project"].work.reset_baseline && entries["project"].queued);
        let next = Entry::replacement(other, Some(&entries["project"]));
        assert!(!next.queued);
    }
    let mut returned = current.clone();
    returned.reset_baseline = false;
    assert!(finish_admission(&mut entries, &returned).is_some());
    assert!(!entries["project"].work.reset_baseline);
    returned.reset_baseline = true;
    assert!(finish_admission(&mut entries, &returned).is_some());
    assert!(!entries["project"].work.reset_baseline);
    for change_run in [false, true] {
        let mut other = current.clone();
        if change_run {
            other.run.run_token = uuid::Uuid::new_v4().to_string();
        } else {
            other.binding.generation += 1;
        }
        let next = Entry::replacement(other, Some(&entries["project"]));
        assert!(next.work.reset_baseline);
    }
    entries.get_mut("project").unwrap().work.cancelled.cancel();
    assert!(finish_admission(&mut entries, &returned).is_none());
}
