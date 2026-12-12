use firemage_cli_support::backend::Backend;
use firemage_test_support::job::{RUN, run, server, vm};
use serde_json::json;

#[tokio::test]
async fn follows_started_run_logs_status_and_outputs_after_next_run_starts() {
    let log = json!({"text":"","stderr":"","base64":"","offset":0,"reset":false,"stream":"serial","legacy_available":false});
    let mut next = vm();
    next["started_run_id"] = json!("00000000-0000-4000-8000-000000000002");
    let (url, server) = server(vec![
        ("/v1/vms/vm/actions".into(), vm()),
        (
            format!("/v1/vms/vm/logs?run={RUN}&stream=serial&offset=0"),
            log.clone(),
        ),
        ("/v1/vms/vm/actions".into(), next),
        (format!("/v1/vms/vm/runs/{RUN}"), run("stopped")),
        (
            format!("/v1/vms/vm/logs?run={RUN}&stream=serial&offset=0"),
            log,
        ),
        (format!("/v1/vms/vm/runs/{RUN}"), run("stopped")),
        (
            format!("/v1/vms/vm/directory?inode=2&run={RUN}"),
            json!({"inode":2,"entries":[],"max_file_bytes":1024}),
        ),
    ]);
    let client = firemage_client::Client::new(&url, None, None).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let entry = serde_json::from_value(json!({
        "config":{"version":1,"vm":{"name":"job","kind":"job"}},
        "outputs":[{"path":"optional.txt","optional":true}]
    }))
    .unwrap();
    let outcome = super::follow(
        &Backend::Remote(client),
        "vm",
        &entry,
        &super::ApplyOptions {
            no_run: false,
            from: None,
            quiet: false,
            output_dir: directory.path().into(),
            timeout: 5,
            rebuild: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(outcome.exit_code, 7);
    assert_eq!(outcome.run.unwrap().id, RUN);
    assert_eq!(outcome.vm.state, firemage_wire::VmState::Stopped);
    assert_eq!(outcome.outputs.unwrap(), directory.path().join("job/1"));
    server.join().unwrap();
}
