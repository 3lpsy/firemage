use firemage_wire::{PolicyAttachments, VmSpec};
use serde_json::json;

#[test]
fn legacy_input_serializes_to_ordered_arrays_and_retains_update_provenance() {
    let legacy: VmSpec =
        serde_json::from_value(json!({"name":"vm","egress_policy":"one"})).unwrap();
    let current: VmSpec =
        serde_json::from_value(json!({"name":"vm","egress_policies":["one"]})).unwrap();
    assert_eq!(legacy.egress_policies, current.egress_policies);
    assert!(!legacy.egress_policies.is_explicit_list());
    assert!(current.egress_policies.is_explicit_list());
    let value = serde_json::to_value(legacy).unwrap();
    assert_eq!(value["egress_policies"], json!(["one"]));
    assert!(value.get("egress_policy").is_none());
    for legacy in [json!(null), json!("one")] {
        for current in [json!([]), json!(["one"])] {
            assert!(
                serde_json::from_value::<VmSpec>(
                    json!({"name":"vm","egress_policy":legacy,"egress_policies":current})
                )
                .is_err()
            );
        }
    }
}

#[test]
fn attachments_reject_duplicates_and_more_than_thirty_two_policies() {
    let valid = |_: &str| Ok(());
    assert!(
        PolicyAttachments::from(vec!["one".into(), "one".into()])
            .ensure_valid(valid)
            .is_err()
    );
    assert!(
        PolicyAttachments::from((0..33).map(|i| i.to_string()).collect::<Vec<_>>())
            .ensure_valid(valid)
            .is_err()
    );
    assert!(
        PolicyAttachments::from((0..32).map(|i| i.to_string()).collect::<Vec<_>>())
            .ensure_valid(valid)
            .is_ok()
    );
}
