use firemage_test_support::job::{RUN, vm};

#[test]
fn missing_started_run_is_rejected_instead_of_guessing_latest() {
    let mut value = vm();
    value.as_object_mut().unwrap().remove("started_run_id");
    let vm = serde_json::from_value(value).unwrap();
    assert!(
        super::started_run(&vm)
            .unwrap_err()
            .to_string()
            .contains("did not identify")
    );
    assert!(
        matches!(super::stop_action(Some(RUN)), firemage_wire::VmAction::StopRun { run_id } if run_id == RUN)
    );
}
