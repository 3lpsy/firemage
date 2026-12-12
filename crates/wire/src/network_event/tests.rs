use super::*;
use crate::{MonitoringLevel, MonitoringSpec};

#[test]
fn filter_validates_kinds_limits_and_text() {
    let mut filter = NetworkEventFilter {
        kind: Some("flow,drop".into()),
        ..Default::default()
    };
    assert_eq!(
        filter.kinds().unwrap(),
        [NetworkEventKind::Flow, NetworkEventKind::Drop]
    );
    assert_eq!(filter.limit(), NETWORK_EVENT_DEFAULT_LIMIT);
    filter.validate().unwrap();
    filter.kind = Some("bogus".into());
    assert!(filter.validate().is_err());
    filter.kind = None;
    filter.limit = Some(5000);
    assert!(filter.validate().is_err());
    filter.limit = Some(0);
    assert!(filter.validate().is_err());
    filter.limit = None;
    filter.q = Some("x".repeat(257));
    assert!(filter.validate().is_err());
    filter.q = Some("api.example".into());
    filter.run = Some("../x".into());
    assert!(filter.validate().is_err());
    filter.run = Some("01234567-89ab-cdef-0123-456789abcdef".into());
    filter.validate().unwrap();
    let parsed: NetworkEventFilter =
        serde_json::from_str(r#"{"verdict":"denied","port":443}"#).unwrap();
    assert_eq!(parsed.verdict, Some(Verdict::Denied));
    assert!(serde_json::from_str::<NetworkEventFilter>(r#"{"extra":1}"#).is_err());
}

#[test]
fn kinds_and_verdicts_round_trip_and_parse_leniently() {
    for kind in NetworkEventKind::ALL {
        assert_eq!(NetworkEventKind::parse(kind.as_str()).unwrap(), kind);
        assert_eq!(
            serde_json::to_value(kind).unwrap(),
            Value::String(kind.as_str().into())
        );
    }
    assert_eq!(Verdict::parse("denied"), Verdict::Denied);
    assert_eq!(Verdict::parse("nonsense"), Verdict::Unknown);
    assert!(Verdict::parse_strict("nonsense").is_err());
    assert!(
        NetworkClear {
            run: Some("bad".into())
        }
        .validate()
        .is_err()
    );
}

#[test]
fn monitoring_spec_defaults_off_and_levels_parse() {
    let spec: MonitoringSpec = serde_json::from_str("{}").unwrap();
    assert!(spec.is_off() && !spec.is_pcap());
    let pcap: MonitoringSpec = serde_json::from_str(r#"{"network":true,"level":"pcap"}"#).unwrap();
    assert!(pcap.is_pcap());
    assert_eq!(
        MonitoringLevel::parse("metadata").unwrap(),
        MonitoringLevel::Metadata
    );
    assert!(MonitoringLevel::parse("full").is_err());
    assert!(serde_json::from_str::<MonitoringSpec>(r#"{"network":true,"payload":true}"#).is_err());
}

#[test]
fn websocket_protocol_filter_and_session_metadata_are_strict() {
    use crate::{NetworkProtocol, WebSocketSession};
    let filter: NetworkEventFilter =
        serde_json::from_value(serde_json::json!({"protocol":"websocket"})).unwrap();
    assert_eq!(filter.protocol, Some(NetworkProtocol::WebSocket));
    assert!(
        serde_json::from_value::<NetworkEventFilter>(serde_json::json!({"protocol":"ftp"}))
            .is_err()
    );
    let mut detail = serde_json::json!({"protocol":"websocket", "websocket": {
        "session_id":"01234567-89ab-cdef-0123-456789abcdef", "revision":1,
        "state":"open", "started_at_ms":1000, "updated_at_ms":1000,
    }});
    WebSocketSession::from_detail(Some(&detail))
        .unwrap()
        .unwrap();
    detail["websocket"]["termination"] = "peer_eof".into();
    assert!(WebSocketSession::from_detail(Some(&detail)).is_err());
    detail["websocket"]["state"] = "closed".into();
    assert!(
        WebSocketSession::from_detail(Some(&detail))
            .unwrap()
            .unwrap()
            .is_terminal()
    );
    detail["websocket"]["updated_at_ms"] = 999.into();
    assert!(WebSocketSession::from_detail(Some(&detail)).is_err());
}
