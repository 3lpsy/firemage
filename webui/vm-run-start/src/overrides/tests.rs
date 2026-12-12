use super::*;

fn baseline() -> Baseline {
    Baseline::of(
        &json!({"vcpus":2,"memory_mib":512,"userdata":"echo base","workload":{"command":["/bin/true"]}}),
    )
}

#[test]
fn unchanged_sections_are_omitted_and_changed_ones_validated() {
    let base = baseline();
    assert_eq!(base.draft().build(&base).unwrap(), None);
    let mut draft = base.draft();
    draft.vcpus = "4".into();
    draft.environment = vec![("TOKEN".into(), json!({"secret":"api"}))];
    draft.command = r#"["/bin/sh","-c","exit 1"]"#.into();
    let built = draft.build(&base).unwrap().unwrap();
    assert_eq!(
        built,
        json!({"vcpus":4,"environment":{"TOKEN":{"secret":"api"}},"command":["/bin/sh","-c","exit 1"]})
    );
    for (field, value, tab) in [
        ("vcpus", "0", Tab::Resources),
        ("memory", "16", Tab::Resources),
        ("metadata", "{not json", Tab::Metadata),
        ("command", "[\"\"]", Tab::Command),
    ] {
        let mut draft = base.draft();
        match field {
            "vcpus" => draft.vcpus = value.into(),
            "memory" => draft.memory = value.into(),
            "metadata" => draft.metadata = value.into(),
            _ => draft.command = value.into(),
        }
        assert_eq!(draft.build(&base).unwrap_err().0, tab, "{field}");
    }
    let mut draft = base.draft();
    draft.environment = vec![(" ".into(), json!("x"))];
    assert_eq!(draft.build(&base).unwrap_err().0, Tab::Environment);
    draft.environment = vec![("9bad".into(), json!("x"))];
    assert_eq!(draft.build(&base).unwrap_err().0, Tab::Environment);
    draft.environment = vec![("A".into(), json!("x")), ("A ".into(), json!("y"))];
    assert!(draft.build(&base).unwrap_err().1.contains("listed twice"));
}

#[test]
fn monitoring_is_sent_only_when_changed_from_the_vm_setting() {
    let base = baseline();
    assert_eq!(base.monitoring, "off");
    let mut draft = base.draft();
    draft.monitoring = "off".into();
    assert_eq!(draft.build(&base).unwrap(), None);
    draft.monitoring = "pcap".into();
    assert_eq!(
        draft.build(&base).unwrap().unwrap(),
        json!({"monitoring":{"network":true,"level":"pcap"}})
    );
    let pcap = Baseline::of(
        &json!({"vcpus":2,"memory_mib":512,"monitoring":{"network":true,"level":"pcap"}}),
    );
    assert_eq!(pcap.monitoring, "pcap");
    assert_eq!(pcap.draft().build(&pcap).unwrap(), None);
    let mut draft = pcap.draft();
    draft.monitoring = "off".into();
    assert_eq!(
        draft.build(&pcap).unwrap().unwrap(),
        json!({"monitoring":{"network":false}})
    );
    draft.monitoring = "full".into();
    assert_eq!(draft.build(&pcap).unwrap_err().0, Tab::Network);
}

#[test]
fn tabs_follow_the_vm_shape_in_display_order() {
    assert_eq!(Tab::shown(true, true), Tab::ALL);
    assert!(Tab::shown(true, true).ends_with(&[Tab::Metadata, Tab::Network]));
    assert_eq!(
        Tab::shown(false, false),
        [Tab::Userdata, Tab::Environment, Tab::Resources]
    );
}
