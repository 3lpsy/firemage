use super::*;
use serde_json::json;
#[test]
fn graceful_shutdown_retains_only_refresh_and_owned_force_stop() {
    for phase in ["accepted", "unconfirmed"] {
        let vm = json!({"state":"running", "shutdown_operation":{"phase":phase}, "spec":{}});
        let available: Vec<_> = controls(&vm, &Value::Null)
            .into_iter()
            .filter(|(_, _, enabled)| *enabled)
            .map(|(_, action, _)| action)
            .collect();
        assert_eq!(available, ["stop", "refresh"]);
        let mut external = vm;
        external["spec"]["socket"] = json!("/run/external.sock");
        let available: Vec<_> = controls(&external, &Value::Null)
            .into_iter()
            .filter(|(_, _, enabled)| *enabled)
            .map(|(_, action, _)| action)
            .collect();
        assert_eq!(available, ["refresh"]);
    }
}
#[test]
fn start_prepares_while_manual_launch_requires_an_unprepared_unrestricted_vm() {
    let enabled = |state, mode, network, action| {
        controls(
            &json!({"state":state,"spec":{"security":{"mode":mode},"network":network}}),
            &json!([{"name":"review","policy":{"mode":"firemage-only"}}]),
        )
        .into_iter()
        .find(|(_, cmd, _)| *cmd == action)
        .unwrap()
        .2
    };
    for state in ["defined", "stopped", "failed", "ready"] {
        assert!(enabled(state, "jailed", Value::Null, "start"));
        assert!(!enabled(state, "jailed", Value::Null, "launch"));
    }
    assert!(enabled("ready", "jailed", Value::Null, "stop"));
    assert!(enabled("defined", "trusted", Value::Null, "launch"));
    assert!(!enabled("ready", "trusted", Value::Null, "launch"));
    assert!(!enabled(
        "defined",
        "trusted",
        json!({"network":"review"}),
        "launch"
    ));
    assert!(!enabled("paused", "jailed", Value::Null, "start"));
    for state in [
        "defined", "ready", "running", "paused", "stopped", "failed", "unknown",
    ] {
        assert_eq!(
            enabled(state, "jailed", Value::Null, "pause"),
            state == "running"
        );
        assert_eq!(
            enabled(state, "jailed", Value::Null, "shutdown"),
            state == "running"
        );
        assert_eq!(
            enabled(state, "jailed", Value::Null, "resume"),
            state == "paused"
        );
    }
    assert!(enabled("failed", "jailed", Value::Null, "stop"));
    let job = controls(
        &json!({"state":"stopped","spec":{"kind":"job","security":{"mode":"trusted"}}}),
        &Value::Null,
    );
    let job_enabled = |action: &str| job.iter().find(|(_, c, _)| *c == action).unwrap().2;
    assert!(job_enabled("start") && !job_enabled("prepare") && !job_enabled("launch"));
    let external = controls(
        &json!({"state":"running", "spec":{"socket":"/run/external.sock", "security":{"mode":"external"}}}),
        &Value::Null,
    );
    assert!(
        !external
            .iter()
            .find(|(_, command, _)| *command == "stop")
            .unwrap()
            .2
    );
    assert!(
        external
            .iter()
            .find(|(_, command, _)| *command == "shutdown")
            .unwrap()
            .2
    );
}
#[test]
fn network_uuid_takes_precedence_over_another_networks_display_name() {
    let selected = "10000000-0000-4000-8000-000000000001";
    let networks = json!([
        {"id":"10000000-0000-4000-8000-000000000002", "name":selected,"policy":{"mode":"unrestricted"}},
        {"id":selected,"name":"review","policy":{"mode":"firemage-only"}}
    ]);
    let actions = controls(
        &json!({"state":"stopped","spec":{"security":{"mode":"trusted"},"network":{"network":selected}}}),
        &networks,
    );
    assert!(
        !actions
            .iter()
            .find(|(_, action, _)| *action == "launch")
            .unwrap()
            .2
    );
}
