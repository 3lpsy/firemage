use super::OperationGate;
use std::{panic::AssertUnwindSafe, time::Duration};

#[tokio::test]
async fn poisoned_admission_refuses_nested_operations_and_wakes_the_update() {
    let gate = OperationGate::default();
    let permit = gate.enter().unwrap();
    let mut freeze = Box::pin(gate.freeze());
    assert!(
        tokio::time::timeout(Duration::from_millis(10), &mut freeze)
            .await
            .is_err()
    );
    assert!(
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            let _guard = gate.0.state.lock().unwrap();
            panic!("interrupt an admission state change");
        }))
        .is_err()
    );
    permit
        .scope(async {
            assert!(gate.enter().is_err());
        })
        .await;
    assert!(
        tokio::time::timeout(Duration::from_secs(1), freeze)
            .await
            .unwrap()
            .is_err()
    );
    assert!(gate.enter().is_err());
}

#[tokio::test]
async fn detached_operations_keep_the_callers_vm_span() {
    const VM: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    let span = firemage_vm_log_layer::vm_span!(VM, Disk);
    let entered = span.enter();
    super::spawn_operation(async { tracing::info!("detached step") })
        .await
        .unwrap();
    drop(entered);
    assert_eq!(
        recorded.for_vm(VM),
        vec![(
            firemage_vm_log_layer::VmLogSource::Disk,
            "detached step".into()
        )]
    );
}
