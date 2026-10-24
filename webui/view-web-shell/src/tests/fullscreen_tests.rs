use super::unavailable;
use serde_json::json;

#[test]
fn a_route_session_name_is_validated_before_the_shell_opens() {
    let vm = json!({"state": "running", "spec": {"web_terminal": {}}});
    for name in [None, Some("claude"), Some("main")] {
        assert_eq!(unavailable(&vm, true, name), None, "{name:?}");
    }
    for name in ["Claude", "a b", "\u{1b}[2J", ".hidden"] {
        assert!(unavailable(&vm, true, Some(name)).is_some(), "{name}");
    }
    assert!(unavailable(&vm, false, None).is_some());
}
