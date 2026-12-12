use super::*;
use firemage_wire::{IsolationMode, VmMaintenancePhase};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn helper_restart_waits_for_guest_exit_and_force_stop_cancels_start() {
    let mut vm = fixture("running", "Running", false).await;
    vm.runtime.config.allow_trusted_vms = Some(true);
    let row = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    let mut spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
    spec.security.mode = IsolationMode::Trusted;
    spec.rootfs = Some(serde_json::from_value(json!({"kind":"oci", "image":"example.com/app:latest", "connection":{"route":{"mode":"direct"}}})).unwrap());
    firemage_queries::update_vm_spec_live(
        &vm.runtime.db,
        row,
        spec.name.clone(),
        serde_json::to_string(&spec).unwrap(),
    )
    .await
    .unwrap();
    let task = {
        let (runtime, owner, id) = (vm.runtime.clone(), vm.owner.clone(), vm.id.clone());
        tokio::spawn(async move { runtime.action(&owner, &id, VmAction::Restart).await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while vm.shutdown_calls.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        vm.runtime
            .maintenance_operation(&vm.id)
            .unwrap()
            .unwrap()
            .phase,
        VmMaintenancePhase::ShuttingDown
    );
    assert!(
        vm.runtime
            .action(&vm.owner, &vm.id, VmAction::start())
            .await
            .unwrap_err()
            .to_string()
            .contains("maintenance")
    );
    // The mock API lives outside the disposable VMM process; retire its listener on Stop too.
    vm._server.abort();
    let _ = (&mut vm._server).await;
    let row = firemage_queries::vm(&vm.runtime.db, &vm.owner, &vm.id)
        .await
        .unwrap();
    std::fs::remove_file(&row.socket).unwrap();
    vm.runtime
        .action(&vm.owner, &vm.id, VmAction::Stop)
        .await
        .unwrap();
    let error = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("cancelled"), "{error}");
    assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        vm.runtime
            .maintenance_operation(&vm.id)
            .unwrap()
            .unwrap()
            .phase,
        VmMaintenancePhase::Failed
    );
}
