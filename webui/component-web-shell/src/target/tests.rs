use super::Target;
use serde_json::json;

#[test]
fn targets_send_only_a_name_and_round_trip_through_routes() {
    let session = Target::Session("claude".into());
    assert_eq!(Target::Ephemeral.body(), json!({}));
    assert_eq!(session.body(), json!({"session": "claude"}));
    assert_eq!(Target::Main.body(), json!({"main": true}));
    assert_eq!(session.route("vm-1"), "/vms/vm-1/shell/claude");
    assert_eq!(Target::Ephemeral.route("vm-1"), "/vms/vm-1/shell");
    for target in [Target::Ephemeral, session, Target::Main] {
        assert_eq!(Target::from_name(target.name()), target);
    }
    assert!(Target::Main.is_persistent() && !Target::Ephemeral.is_persistent());
}
