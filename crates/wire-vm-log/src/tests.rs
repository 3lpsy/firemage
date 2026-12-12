use crate::*;
use std::collections::BTreeMap;

fn record(seq: u64, level: VmLogLevel, source: VmLogSource, message: &str) -> VmLogRecord {
    VmLogRecord {
        seq,
        at: 1_000 + seq as i64,
        level,
        source,
        message: message.into(),
        fields: BTreeMap::from([("mount".into(), "Cache-A".into())]),
    }
}

#[test]
fn query_parses_into_a_filter_and_rejects_bad_input() {
    let filter = VmLogQuery {
        source: Some("mount, boot".into()),
        level: Some(VmLogLevel::Warn),
        q: Some("Cache".into()),
        ..Default::default()
    }
    .validate()
    .unwrap();
    assert_eq!(filter.sources, vec![VmLogSource::Mount, VmLogSource::Boot]);
    assert_eq!(
        (filter.order, filter.limit, filter.text.as_str()),
        (VmLogOrder::Desc, VM_LOG_DEFAULT_LIMIT, "cache")
    );
    for bad in [
        VmLogQuery {
            source: Some("kernel".into()),
            ..Default::default()
        },
        VmLogQuery {
            q: Some("x".repeat(VM_LOG_MAX_SEARCH + 1)),
            ..Default::default()
        },
        VmLogQuery {
            limit: Some(0),
            ..Default::default()
        },
        VmLogQuery {
            since: Some(5),
            until: Some(4),
            ..Default::default()
        },
        VmLogQuery {
            since: Some(-1),
            ..Default::default()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn query_string_rejects_unknown_parameters_and_levels() {
    let parse = |text: &str| serde_json::from_str::<VmLogQuery>(text);
    assert!(parse(r#"{"level":"trace"}"#).is_err());
    assert!(parse(r#"{"levle":"warn"}"#).is_err());
    assert_eq!(
        parse(r#"{"order":"asc"}"#).unwrap().order,
        Some(VmLogOrder::Asc)
    );
}

#[test]
fn filter_matches_level_source_time_cursor_and_text() {
    let filter = VmLogQuery {
        source: Some("mount".into()),
        level: Some(VmLogLevel::Info),
        q: Some("cache-a".into()),
        since: Some(1_002),
        before: Some(9),
        ..Default::default()
    }
    .validate()
    .unwrap();
    assert!(filter.is_match(&record(5, VmLogLevel::Warn, VmLogSource::Mount, "attached")));
    assert!(!filter.is_match(&record(
        5,
        VmLogLevel::Debug,
        VmLogSource::Mount,
        "attached"
    )));
    assert!(!filter.is_match(&record(5, VmLogLevel::Warn, VmLogSource::Boot, "attached")));
    assert!(!filter.is_match(&record(1, VmLogLevel::Warn, VmLogSource::Mount, "attached")));
    assert!(!filter.is_match(&record(9, VmLogLevel::Warn, VmLogSource::Mount, "attached")));
    let mut other = record(5, VmLogLevel::Warn, VmLogSource::Mount, "attached");
    other.fields.clear();
    assert!(!filter.is_match(&other));
}

#[test]
fn vm_id_accepts_only_canonical_uuids() {
    assert!(VmId::parse("3f2a8c1e-0b4d-4e6f-8a9b-0c1d2e3f4a5b").is_some());
    for bad in [
        "",
        "../etc",
        "3F2A8C1E-0B4D-4E6F-8A9B-0C1D2E3F4A5B",
        "3f2a8c1e0b4d4e6f8a9b0c1d2e3f4a5b",
        "3f2a8c1e-0b4d-4e6f-8a9b-0c1d2e3f4a5/",
    ] {
        assert!(VmId::parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn sources_round_trip_by_name() {
    for source in VmLogSource::ALL {
        assert_eq!(VmLogSource::parse(source.as_str()), Some(source));
        assert_eq!(
            serde_json::to_string(&source).unwrap(),
            format!("\"{}\"", source.as_str())
        );
    }
}
