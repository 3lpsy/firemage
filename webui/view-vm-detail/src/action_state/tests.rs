use super::*;
use serde_json::json;

#[test]
fn stop_interrupts_asset_preparation_and_ignores_its_late_failure() {
    for action in ["start", "prepare", "launch"] {
        let mut state = ActionState::default();
        let preparing = state.begin_action(action).unwrap();
        assert!(state.is_interruptible());
        assert!(state.begin_action("start").is_none());
        assert!(state.begin_action("refresh").is_none());
        let stopping = state.begin_action("stop").unwrap();
        assert!(!state.is_interruptible());
        assert!(state.begin_action("stop").is_none());
        assert!(!state.finish(
            preparing,
            action,
            Err(ApiError::http(400, "asset refresh cancelled"))
        ));
        assert!(state.begin_action("start").is_none());
        assert!(state.finish(stopping, "stop", Ok(())));
        assert!(!state.finish(
            preparing,
            action,
            Err(ApiError::http(400, "asset refresh cancelled"))
        ));
        assert!(state.message().is_empty());
        assert!(state.begin_action("start").is_some());
    }
}

#[test]
fn unsuccessful_stop_keeps_its_error_when_cancelled_start_finishes() {
    let mut state = ActionState::default();
    let starting = state.begin_action("start").unwrap();
    let stopping = state.begin_action("stop").unwrap();
    assert!(state.finish(
        stopping,
        "stop",
        Err(ApiError::http(403, "administrator required"))
    ));
    assert!(!state.finish(
        starting,
        "start",
        Err(ApiError::http(400, "asset refresh cancelled"))
    ));
    assert_eq!(state.message(), "administrator required (HTTP 403)");
    for action in ["pause", "resume", "shutdown", "refresh", "delete"] {
        state.begin();
        assert!(state.begin_action(action).is_some());
        assert!(!state.is_interruptible());
        assert!(state.begin_action("stop").is_none());
    }
}

#[test]
fn a_confirmed_state_clears_only_an_interrupted_lifecycle_action() {
    for (action, expected) in [
        ("start", "running"),
        ("launch", "running"),
        ("resume", "running"),
        ("prepare", "ready"),
        ("pause", "paused"),
        ("stop", "stopped"),
        ("shutdown", "stopped"),
    ] {
        let mut state = ActionState::default();
        let generation = state.begin();
        state.finish(generation, action, Err(ApiError::transport()));
        assert!(state.message().contains("Checking the VM state"));
        assert!(!state.reconcile(
            generation,
            "vm",
            action,
            &json!({"id":"other", "state":expected})
        ));
        assert!(!state.reconcile(
            generation,
            "vm",
            action,
            &json!({"id":"vm", "state":"starting"})
        ));
        assert!(state.reconcile(
            generation,
            "vm",
            action,
            &json!({"id":"vm", "state":expected})
        ));
        assert!(state.message().is_empty());
        assert!(!state.is_recovering(generation));
    }
}

#[test]
fn a_server_error_is_not_hidden_by_a_matching_vm_state() {
    let mut state = ActionState::default();
    let generation = state.begin();
    state.finish(
        generation,
        "start",
        Err(ApiError::http(400, "credential unavailable")),
    );
    assert!(!state.reconcile(
        generation,
        "vm",
        "start",
        &json!({"id":"vm", "state":"running"})
    ));
    assert_eq!(state.message(), "credential unavailable (HTTP 400)");
    assert!(!state.is_recovering(generation));
}

#[test]
fn late_responses_cannot_replace_or_clear_a_newer_action_error() {
    let mut state = ActionState::default();
    let old = state.begin();
    state.finish(old, "start", Err(ApiError::transport()));
    let current = state.begin();
    state.finish(
        current,
        "stop",
        Err(ApiError::http(403, "permission denied")),
    );
    assert!(!state.finish(old, "start", Err(ApiError::transport())));
    assert!(!state.reconcile(old, "vm", "start", &json!({"id":"vm", "state":"running"})));
    state.stop_recovery(old);
    assert_eq!(state.message(), "permission denied (HTTP 403)");
}

#[test]
fn shutdown_acceptance_is_not_completion_and_other_actions_are_not_inferred() {
    let mut state = ActionState::default();
    let generation = state.begin();
    state.finish(generation, "shutdown", Err(ApiError::transport()));
    for phase in ["accepted", "unconfirmed"] {
        assert!(!state.reconcile(
            generation,
            "vm",
            "shutdown",
            &json!({
                "id":"vm", "state":"running", "shutdown_operation":{"phase":phase}
            })
        ));
    }
    for action in ["delete", "delete-run", "refresh"] {
        let generation = state.begin();
        state.finish(generation, action, Err(ApiError::transport()));
        assert!(!state.is_recovering(generation));
        assert!(!state.message().contains("Checking"));
        assert!(!state.reconcile(
            generation,
            "vm",
            action,
            &json!({"id":"vm", "state":"stopped"})
        ));
    }
}

#[test]
fn failed_vm_observation_ends_recovery_with_the_server_reason() {
    for vm in [
        json!({"id":"vm", "state":"running", "error":"credential worker failed"}),
        json!({"id":"vm", "state":"failed"}),
    ] {
        let mut state = ActionState::default();
        let generation = state.begin();
        state.finish(generation, "start", Err(ApiError::transport()));
        assert!(!state.reconcile(generation, "vm", "start", &vm));
        assert!(!state.is_recovering(generation));
        assert!(state.message().contains("failed"));
        assert!(!state.message().contains("Checking"));
    }
}

#[test]
fn missed_running_interval_ends_with_uncertainty() {
    let mut state = ActionState::default();
    let generation = state.begin_action("start").unwrap();
    state.finish(generation, "start", Err(ApiError::transport()));
    let completed = json!({"id":"vm", "state":"stopped", "error":null});
    for _ in 0..12 {
        assert!(!state.reconcile(generation, "vm", "start", &completed));
        if !state.retry_recovery(generation) {
            break;
        }
    }
    assert!(!state.is_recovering(generation));
    assert!(state.message().contains("Unable to confirm"));
    assert!(!state.message().contains("Checking"));
    assert!(state.begin_action("start").is_some());
}

#[test]
fn recovery_retry_budget_does_not_overwrite_newer_action_errors() {
    let mut state = ActionState::default();
    let old = state.begin_action("start").unwrap();
    state.finish(old, "start", Err(ApiError::transport()));
    let current = state.begin_action("stop").unwrap();
    state.finish(
        current,
        "stop",
        Err(ApiError::http(403, "administrator required")),
    );
    for _ in 0..20 {
        assert!(!state.retry_recovery(old));
    }
    assert_eq!(state.message(), "administrator required (HTTP 403)");
}
