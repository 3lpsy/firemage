use super::*;
use serde_json::json;

fn job() -> VmSpec {
    serde_json::from_value(json!({
        "name":"job","kind":"job","rootfs":{"kind":"oci","image":"example/runner:stable"},
        "environment":{"KEEP":"base","REPLACE":"base"}
    }))
    .unwrap()
}

#[test]
fn apply_merges_environment_and_replaces_scalar_fields() {
    let overrides: RunOverrides = serde_json::from_value(json!({
        "command":["/bin/sh","-c","exit 3"],
        "environment":{"REPLACE":"run","EXTRA":{"secret":"token"}},
        "userdata":"echo run","vcpus":2,"memory_mib":512
    }))
    .unwrap();
    let effective = overrides.apply(&job()).unwrap();
    assert_eq!(
        effective.environment["KEEP"],
        EnvironmentValue::Plain("base".into())
    );
    assert_eq!(
        effective.environment["REPLACE"],
        EnvironmentValue::Plain("run".into())
    );
    assert_eq!(
        effective.environment["EXTRA"],
        EnvironmentValue::Secret {
            secret: "token".into()
        }
    );
    assert_eq!(effective.workload.unwrap().command.unwrap()[2], "exit 3");
    assert_eq!(effective.userdata.as_deref(), Some("echo run"));
    assert_eq!((effective.vcpus, effective.memory_mib), (2, 512));
    assert!(RunOverrides::default().is_empty());
    assert_eq!(
        serde_json::to_value(RunOverrides::default()).unwrap(),
        json!({})
    );
}

#[test]
fn apply_rejects_values_the_spec_validation_refuses() {
    for overrides in [
        json!({"vcpus":0}),
        json!({"memory_mib":16}),
        json!({"command":[""]}),
        json!({"metadata":{"job":"review"}}),
        json!({"environment":{"9bad":"x"}}),
    ] {
        let overrides: RunOverrides = serde_json::from_value(overrides.clone()).unwrap();
        assert!(overrides.apply(&job()).is_err(), "{overrides:?}");
    }
    let oversized = RunOverrides {
        metadata: Some(json!({"blob": "x".repeat(65 * 1024)})),
        ..Default::default()
    };
    assert!(oversized.validate().is_err());
    assert!(serde_json::from_value::<RunOverrides>(json!({"unknown":1})).is_err());
}

#[test]
fn run_state_round_trips_and_delete_bounds_ids() {
    assert!(RunState::Stopped.is_terminal() && RunState::Failed.is_terminal());
    assert!(!RunState::Running.is_terminal());
    for state in [RunState::Starting, RunState::Paused, RunState::Unknown] {
        assert_eq!(RunState::parse(state.as_str()), state);
    }
    assert_eq!(RunState::parse("garbage"), RunState::Unknown);
    assert!(RunDelete { ids: vec![] }.validate().is_err());
    assert!(
        RunDelete {
            ids: vec!["not-a-uuid".into()]
        }
        .validate()
        .is_err()
    );
    assert!(
        RunDelete {
            ids: vec!["10000000-0000-4000-8000-000000000001".into()]
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn inline_userdata_override_replaces_a_userdata_asset() {
    let mut spec = job();
    spec.userdata_asset = Some("00000000-0000-4000-8000-000000000001".into());
    let overrides = RunOverrides {
        userdata: Some("echo run".into()),
        ..Default::default()
    };
    let effective = overrides.apply(&spec).unwrap();
    assert_eq!(effective.userdata.as_deref(), Some("echo run"));
    assert!(effective.userdata_asset.is_none());
    let untouched = RunOverrides::default().apply(&spec).unwrap();
    assert_eq!(untouched.userdata_asset, spec.userdata_asset);
}
