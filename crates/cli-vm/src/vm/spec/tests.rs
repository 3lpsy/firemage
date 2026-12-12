use firemage_test_support::job::{RUN, run, server, vm};
use serde_json::json;

#[tokio::test]
async fn wait_exit_code_pins_run_on_entry_despite_next_running_vm() {
    let (url, server) = server(vec![
        ("/v1/vms/vm".into(), vm()),
        ("/v1/vms/vm/runs".into(), json!({"runs":[run("running")]})),
        ("/v1/vms/vm/actions".into(), vm()),
        (format!("/v1/vms/vm/runs/{RUN}"), run("stopped")),
    ]);
    let client = firemage_client::Client::new(&url, None, None).unwrap();
    let (vm, run) = super::wait_result(&client, "vm", 5, true, None)
        .await
        .unwrap();
    assert_eq!(vm.state, firemage_wire::VmState::Stopped);
    assert_eq!(run.unwrap().exit_code, Some(7));
    server.join().unwrap();
}

#[tokio::test]
async fn wait_started_preserves_failure_without_exit_code_flag() {
    let started = serde_json::from_value(vm()).unwrap();
    let (url, server) = server(vec![
        ("/v1/vms/vm/actions".into(), vm()),
        (format!("/v1/vms/vm/runs/{RUN}"), run("failed")),
    ]);
    let client = firemage_client::Client::new(&url, None, None).unwrap();
    let error = super::wait_result(&client, "vm", 5, false, Some(&started))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("VM failed"));
    server.join().unwrap();
}
