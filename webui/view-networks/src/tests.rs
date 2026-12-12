use crate::gateway::Gateway;

#[test]
fn new_network_gateway_follows_valid_subnet_changes() {
    let mut gateway = Gateway::new(None, "172.30.0.0/24");
    assert_eq!(gateway.value, "172.30.0.1");
    gateway.update_subnet("192.0.2.129/25");
    assert_eq!(gateway.value, "192.0.2.129");
    for invalid in ["192.0.2.", "192.0.2.0/31", "192.0.2.0/32", "::/64"] {
        gateway.update_subnet(invalid);
        assert_eq!(gateway.value, "192.0.2.129");
    }
    gateway.update_subnet("198.51.100.252/30");
    assert_eq!(gateway.value, "198.51.100.253");
}

#[test]
fn existing_and_manually_entered_gateways_are_preserved() {
    let mut existing = Gateway::new(Some("192.0.2.254"), "192.0.2.0/24");
    existing.update_subnet("192.0.2.0/23");
    assert_eq!(existing.value, "192.0.2.254");
    let mut new = Gateway::new(None, "192.0.2.0/24");
    new.edit("192.0.2.200".into());
    new.update_subnet("192.0.2.0/23");
    assert_eq!(new.value, "192.0.2.200");
    new.edit(String::new());
    new.update_subnet("198.51.100.0/24");
    assert!(new.value.is_empty());
}

#[test]
fn ipv6_gateway_suggestions_preserve_manual_input_and_family() {
    let mut gateway = Gateway::new(None, "fd30::/64");
    assert_eq!(gateway.value, "fd30::1");
    gateway.update_subnet("fd31:20::/126");
    assert_eq!(gateway.value, "fd31:20::1");
    for invalid in ["fd31::/127", "192.0.2.0/24", "fd31::bad::/64"] {
        gateway.update_subnet(invalid);
        assert_eq!(gateway.value, "fd31:20::1");
    }
    gateway.edit("fd31:20::2".into());
    gateway.update_subnet("fd32::/64");
    assert_eq!(gateway.value, "fd31:20::2");
}

#[test]
fn network_form_emits_only_selected_families_and_preserves_inactive_drafts() {
    use crate::model::{Draft, Families};
    use serde_json::json;
    let mut draft = Draft::new(&json!({"name":"family-form"}));
    let ipv4 = draft.value(None).unwrap();
    assert_eq!(
        ipv4,
        json!({"name":"family-form", "subnet":"172.30.0.0/24",
        "gateway":"172.30.0.1", "policy":{"mode":"isolated"}})
    );
    draft.families = Families::Dual;
    draft.gateway6.edit("fd30::10".into());
    let dual = draft.value(None).unwrap();
    assert_eq!(dual["gateway6"], "fd30::10");
    assert!(dual["gateway"].is_string());
    draft.families = Families::Ipv4;
    assert_eq!(draft.value(None).unwrap(), ipv4);
    draft.families = Families::Ipv6;
    let ipv6 = draft.value(None).unwrap();
    assert_eq!(ipv6["gateway6"], "fd30::10");
    assert!(ipv6.get("gateway").is_none() && ipv6.get("subnet").is_none());
    assert!(Draft::new(&ipv6).families == Families::Ipv6);
}

#[test]
fn host_policy_needs_an_enabled_target_and_does_not_keep_inactive_authority() {
    use crate::model::{Draft, Families};
    use serde_json::json;
    let mut draft = Draft::new(&json!({"name":"host-form"}));
    draft.families = Families::Dual;
    draft.policy = "host-only".into();
    assert!(draft.value(None).is_err());
    draft.address6 = "fd30::1".into();
    assert_eq!(
        draft.value(None).unwrap()["policy"],
        json!({"mode":"host-only", "address6":"fd30::1"})
    );
    draft.families = Families::Ipv4;
    assert!(draft.value(None).is_err());
    draft.address = "172.30.0.1".into();
    assert_eq!(
        draft.value(None).unwrap()["policy"],
        json!({"mode":"host-only", "address":"172.30.0.1"})
    );
}

#[test]
fn traffic_rows_name_the_latest_run_and_unmonitored_vms() {
    use crate::model::{traffic_detail, vm_count};
    use serde_json::json;
    let job = json!({"run":{"number":3,"state":"running"},"monitoring":"metadata"});
    assert_eq!(traffic_detail(&job).as_deref(), Some("run #3, running"));
    let quiet = json!({"run":{"number":14,"state":"stopped"}});
    assert_eq!(
        traffic_detail(&quiet).as_deref(),
        Some("run #14, stopped, monitoring off")
    );
    assert_eq!(
        traffic_detail(&json!({})).as_deref(),
        Some("monitoring off")
    );
    assert_eq!(traffic_detail(&json!({"monitoring":"pcap"})), None);
    assert_eq!(vm_count(&json!({"vm_count":1})).as_deref(), Some("1 VM"));
    assert_eq!(vm_count(&json!({"vm_count":3})).as_deref(), Some("3 VMs"));
    assert_eq!(vm_count(&json!({})), None);
}
