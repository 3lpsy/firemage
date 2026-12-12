use crate::{retention::policy_text, selection::*};
use serde_json::json;
use std::collections::BTreeSet;

#[test]
fn selection_toggles_single_runs_and_all_deletable_runs() {
    let deletable = vec!["a".to_owned(), "b".to_owned()];
    let mut selected = BTreeSet::new();
    selected = toggle(&selected, "a");
    assert!(selected.contains("a") && !is_all_selected(&selected, &deletable));
    selected = toggle_all(&selected, &deletable);
    assert!(is_all_selected(&selected, &deletable));
    selected = toggle(&selected, "a");
    assert_eq!(selected, BTreeSet::from(["b".to_owned()]));
    assert!(toggle_all(&toggle_all(&selected, &deletable), &deletable).is_empty());
    assert!(!is_all_selected(&BTreeSet::new(), &[]));
}

#[test]
fn only_finished_runs_are_deletable() {
    for (state, expected) in [
        ("stopped", true),
        ("failed", true),
        ("running", false),
        ("starting", false),
        ("unknown", false),
    ] {
        assert_eq!(is_deletable(&json!({"state":state})), expected, "{state}");
    }
    assert_eq!(firemage_webui_component_controls::size(1536), "1.5 KiB");
    assert_eq!(
        firemage_webui_component_controls::size(3 * 1024 * 1024 * 1024),
        "3.0 GiB"
    );
}

#[test]
fn policy_line_names_the_kept_run_count() {
    assert_eq!(policy_text(&json!({"kind":"job"})), None);
    assert_eq!(
        policy_text(&json!({"keep_latest":1})).unwrap(),
        "Keeps the latest finished run."
    );
    assert_eq!(
        policy_text(&json!({"keep_latest":10})).unwrap(),
        "Keeps the latest 10 finished runs."
    );
}
