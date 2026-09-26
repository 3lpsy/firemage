use crate::{markers, query, summary, table};
use firemage_webui_routes::NetworkTab;
use serde_json::json;

#[test]
fn query_implies_kinds_per_tab_and_encodes_filters() {
    let empty = query::Filters::default();
    assert_eq!(
        query::query(NetworkTab::Flows, None, &empty, None, None),
        "kind=flow,drop"
    );
    assert_eq!(query::kinds(NetworkTab::Proxy), "http");
    assert_eq!(query::kinds(NetworkTab::Tunnels), "tunnel");
    assert_eq!(query::kinds(NetworkTab::Dns), "dns");
    let filters = query::Filters {
        verdict: "denied".into(),
        q: " api.example.com/v1 ".into(),
        port: "443".into(),
        since: Some(1_700_000_000_000),
        until: None,
    };
    assert_eq!(
        query::query(
            NetworkTab::Proxy,
            Some("run-1"),
            &filters,
            Some(41),
            Some(50)
        ),
        "kind=http&run=run-1&verdict=denied&q=api.example.com%2Fv1&port=443&since=1700000000000&before=41&limit=50"
    );
    let bad_port = query::Filters {
        port: "70000".into(),
        ..Default::default()
    };
    assert_eq!(
        query::query(NetworkTab::Dns, Some(""), &bad_port, None, None),
        "kind=dns"
    );
    assert_eq!(query::summary_query(Some("run-1")), "?run=run-1");
    assert_eq!(query::summary_query(None), "");
    assert_eq!(query::datetime_ms(""), None);
}

#[test]
fn markers_read_as_short_rows() {
    for (detail, label) in [
        (json!({"kind":"boot"}), "Boot"),
        (json!({"kind":"stop"}), "Stop"),
        (json!({"kind":"sampling","rate":4}), "Sampling 1/4"),
        (json!({"kind":"sampling"}), "Sampling 1/1"),
        (json!({"kind":"row-cap"}), "Row cap reached"),
        (json!({"kind":"dropped","count":12}), "Dropped 12 events"),
        (
            json!({"kind":"nflog-unavailable"}),
            "Denied traffic logging unavailable",
        ),
        (json!(null), "Marker"),
    ] {
        assert_eq!(markers::label(&detail), label);
    }
    assert!(markers::is_boundary(&json!({"kind":"stop"})));
    assert!(!markers::is_boundary(&json!({"kind":"sampling"})));
}

#[test]
fn empty_copy_follows_policy_and_monitoring_state() {
    assert!(summary::empty_copy("isolated", false).starts_with("Monitoring is off"));
    assert!(summary::empty_copy("isolated", true).contains("isolated"));
    assert!(summary::empty_copy("host-only", true).contains("host address"));
    assert!(summary::empty_copy("firemage-only", true).contains("including DNS"));
    assert!(summary::empty_copy("unrestricted", true).contains("SNI"));
    assert_eq!(
        summary::empty_title(NetworkTab::Dns),
        "No DNS queries recorded"
    );
    assert_eq!(table::columns(NetworkTab::Flows).len(), 10);
    assert_eq!(table::columns(NetworkTab::Proxy)[0], "");
}
