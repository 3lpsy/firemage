use super::{
    Phase, RoutingContext, Snapshot, Tag,
    fingerprints::{self, Route},
    inspection::Link,
    ownership,
};
use serde_json::{Value, json};

const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const TAP: &str = "fm0123456789";

fn tag() -> Tag {
    let context = RoutingContext::new(std::path::Path::new("/tmp"), 61822, 100).unwrap();
    let identity = firemage_network_types::NetworkIdentity::new(vec![
        firemage_network_types::GuestGateway::new(
            "198.18.10.2".parse().unwrap(),
            "198.18.10.1".parse().unwrap(),
        )
        .unwrap(),
        firemage_network_types::GuestGateway::new(
            "fd70::2".parse().unwrap(),
            "fd70::1".parse().unwrap(),
        )
        .unwrap(),
    ])
    .unwrap();
    let mut tag = Tag::new(ID, &context, identity).unwrap();
    tag.phase = Phase::Active;
    tag
}
fn snapshot(tag: &Tag) -> Snapshot {
    let tables = vec![
        json!({"family":"inet", "name":tag.context.marker_name(), "comment":tag.context.marker_comment()}),
    ];
    Snapshot {
        links: vec![Link {
            name: TAP.into(),
            index: 9,
            tag: Some(tag.clone()),
            raw: json!({"linkinfo":{"info_kind":"tun","info_data":{"type":"tap"}}}),
        }],
        addresses: Vec::new(),
        routes: Default::default(),
        rules: Default::default(),
        nft_objects: tables.iter().map(|table| json!({"table":table})).collect(),
        tables,
    }
}
fn rule() -> Value {
    json!({"priority":100, "src":"all", "table":61822, "protocol":242})
}
fn route() -> Value {
    json!({"dst":"198.18.10.2", "dev":TAP, "table":61822, "protocol":242, "scope":"link", "prefsrc":"198.18.10.1", "flags":[]})
}

#[test]
fn compact_alias_round_trip_retains_full_identity_and_old_tuple() {
    let tag = tag();
    assert_eq!(Tag::parse(&tag.encode().unwrap()).unwrap(), tag);
    assert!(tag.encode().unwrap().len() <= 255);
    let different = RoutingContext {
        table: 61001,
        priority: 90,
        ..tag.context.clone()
    };
    assert!(tag.is_owner(&different, ID));
    let mut different_installation = different;
    different_installation.installation.inode += 1;
    assert!(!tag.is_owner(&different_installation, ID));
    for malformed in ["fmtap2|unknown", "fmtap1|missing", &"x".repeat(256)] {
        assert!(Tag::parse(malformed).is_err());
    }
    let directory = tempfile::tempdir().unwrap();
    let before = RoutingContext::new(directory.path(), 61822, 100).unwrap();
    let moved = directory.path().with_extension("routing-moved");
    std::fs::rename(directory.path(), &moved).unwrap();
    assert_eq!(before, RoutingContext::new(&moved, 61822, 100).unwrap());
    std::fs::remove_dir(moved).unwrap();
}

#[test]
fn numeric_omissions_are_normalized_but_foreign_selectors_are_not_owned() {
    assert!(fingerprints::is_owned_rule(&rule(), 61822, 100));
    for (key, value) in [
        ("fwmark", json!(8)),
        ("iif", json!(TAP)),
        ("uidrange", json!("1000-1001")),
        ("suppress_prefixlength", json!(0)),
        ("goto", json!(32766)),
    ] {
        let mut changed = rule();
        changed[key] = value;
        assert!(!fingerprints::is_owned_rule(&changed, 61822, 100));
    }
    let expected = Route::owned(&route(), false).unwrap();
    let mut numeric = route();
    numeric["scope"] = json!(253);
    numeric["metric"] = json!(0);
    assert_eq!(Route::owned(&numeric, false).unwrap(), expected);
    for (key, value) in [
        ("protocol", json!(4)),
        ("metric", json!(1)),
        ("gateway", json!("198.18.10.3")),
        ("nexthops", json!([{ "dev":TAP }])),
        ("mtu", json!(1200)),
    ] {
        let mut changed = route();
        changed[key] = value;
        assert!(Route::owned(&changed, false).is_err());
    }
    for (destination, ipv6) in [("198.18.10.2", false), ("fd70::2/128", true)] {
        let unreachable = json!({"type":"unreachable", "dst":destination, "table":61822, "protocol":242, "metric":if ipv6 {1024} else {0}});
        let route = Route::owned(&unreachable, ipv6).unwrap();
        assert!(route.unreachable && route.device.is_none() && route.source.is_none());
        assert!(route.arguments("del").contains(&"unreachable".into()));
    }
}

#[test]
fn shared_rule_requires_marker_and_rejects_duplicate_foreign_references() {
    let tag = tag();
    let mut state = snapshot(&tag);
    state.rules[0] = vec![rule()];
    state.routes[0] = vec![route()];
    ownership::ensure_shared(&state, &tag.context).unwrap();
    state.tables.clear();
    assert!(ownership::ensure_shared(&state, &tag.context).is_err());
    state = snapshot(&tag);
    state.rules[0] = vec![rule(), rule()];
    assert!(ownership::ensure_shared(&state, &tag.context).is_err());
    state.rules[0] = vec![json!({"priority":90, "src":"all", "table":61822})];
    assert!(ownership::ensure_shared(&state, &tag.context).is_err());
    state.rules[0] = vec![json!({"priority":100, "src":"all", "table":52000})];
    let error = ownership::ensure_shared(&state, &tag.context)
        .unwrap_err()
        .to_string();
    assert!(error.contains("priority 100") && error.contains("table 61822"));
    state = snapshot(&tag);
    state.routes[0] = vec![json!({"dst":"default", "dev":"foreign", "table":61822})];
    assert!(ownership::ensure_shared(&state, &tag.context).is_err());
}

#[test]
fn foreign_route_on_owned_tap_blocks_link_deletion_even_in_another_table() {
    let tag = tag();
    let mut state = snapshot(&tag);
    state.routes[0] = vec![
        route(),
        json!({"type":"local", "dst":"198.18.10.1", "dev":TAP, "table":255, "protocol":2, "scope":"host", "prefsrc":"198.18.10.1"}),
    ];
    super::routes::ensure_no_foreign_references(&state, &tag, TAP).unwrap();
    state.routes[0]
        .push(json!({"dst":"203.0.113.0/24", "table":52000, "nexthops":[{"dev":TAP, "weight":1}]}));
    assert!(super::routes::ensure_no_foreign_references(&state, &tag, TAP).is_err());
    state.routes[0].pop();
    state.routes[0].push(json!({"dst":"203.0.113.0/24", "table":52000, "dev":"unrelated"}));
    super::routes::ensure_no_foreign_references(&state, &tag, TAP).unwrap();
    state.routes[0][0]["protocol"] = json!(4);
    assert!(super::routes::ensure_no_foreign_references(&state, &tag, TAP).is_err());
}

#[test]
fn full_tap_and_table_ownership_guard_every_derived_name() {
    let tag = tag();
    let mut state = snapshot(&tag);
    ownership::ensure_link(&state, &tag.context, ID, Some(9), true).unwrap();
    assert!(ownership::ensure_link(&state, &tag.context, ID, Some(10), true).is_err());
    state.links[0].tag.as_mut().unwrap().id =
        uuid::Uuid::parse_str("01234567-89ff-cdef-0123-456789abcdef").unwrap();
    assert!(ownership::ensure_link(&state, &tag.context, ID, None, false).is_err());
    state = snapshot(&tag);
    state
        .tables
        .push(json!({"family":"inet", "name":format!("{TAP}services"), "comment":"foreign"}));
    assert!(ownership::ensure_link(&state, &tag.context, ID, None, true).is_err());
    let current = RoutingContext {
        table: 61001,
        priority: 90,
        ..tag.context.clone()
    };
    state = snapshot(&tag);
    assert!(ownership::ensure_link(&state, &current, ID, None, true).is_err());
    ownership::ensure_link(&state, &current, ID, None, false).unwrap();
}

#[path = "tests/foreign_kernel_tests.rs"]
mod foreign_kernel_tests;
#[path = "tests/foreign_route_tests.rs"]
mod foreign_route_tests;
#[path = "tests/neighbor_kernel_tests.rs"]
mod neighbor_kernel_tests;
#[path = "tests/neighbor_tests.rs"]
mod neighbor_tests;
#[path = "tests/recovery_tests.rs"]
mod recovery_tests;
pub(crate) use recovery_tests::fixture_with_id;
