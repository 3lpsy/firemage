use crate::{
    filters::LogFilters,
    format::{clock, highlight, inline_fields, plain_line},
    lines::{LogLines, MAX_LINES},
    sources::{listed_sources, sources_label},
    tail::TailEvent,
};
use firemage_webui_component_log_view::Edge;
use firemage_wire_vm_log::{
    VmLogLevel, VmLogOrder, VmLogPage, VmLogRecord, VmLogSource, VmLogSummary,
};
use std::collections::BTreeMap;

fn record(seq: u64) -> VmLogRecord {
    VmLogRecord {
        seq,
        at: 77_582_005 + seq as i64,
        level: VmLogLevel::Info,
        source: VmLogSource::Mount,
        message: format!("cache sync {seq}"),
        fields: BTreeMap::new(),
    }
}

/// A page as the API returns it: newest first.
fn page(seqs: std::ops::RangeInclusive<u64>, next: Option<u64>) -> VmLogPage {
    VmLogPage {
        records: seqs.rev().map(record).collect(),
        next,
        ..Default::default()
    }
}

#[test]
fn default_filters_read_errors_oldest_first_and_leave_the_fragment_empty() {
    let filters = LogFilters::default();
    assert_eq!(filters.api_query(), "level=error&order=asc");
    assert_eq!(filters.hash_query(), "");
    assert_eq!(filters.edge(), Edge::Bottom);
    assert_eq!(LogFilters::from_query(""), filters);
}

#[test]
fn filters_round_trip_through_the_fragment() {
    let filters = LogFilters {
        sources: [VmLogSource::Mount, VmLogSource::Boot].into(),
        level: VmLogLevel::Warn,
        order: VmLogOrder::Desc,
        q: "cache & 50% hit".into(),
        since: Some(1_000),
        until: Some(2_000),
    };
    let query = filters.hash_query();
    assert_eq!(
        query,
        "source=boot,mount&level=warn&order=desc&q=cache%20%26%2050%25%20hit&since=1000&until=2000"
    );
    assert_eq!(LogFilters::from_query(&query), filters);
    assert_eq!(filters.edge(), Edge::Top);
}

#[test]
fn a_shared_fragment_with_bad_parts_keeps_only_what_parses() {
    let long = "x".repeat(400);
    let filters = LogFilters::from_query(&format!(
        "source=boot,nope&level=loud&order=sideways&since=-5&until=soon&q={long}&extra=1"
    ));
    assert_eq!(filters.sources, [VmLogSource::Boot].into());
    assert_eq!(
        (filters.level, filters.order),
        (VmLogLevel::Error, VmLogOrder::Asc)
    );
    assert_eq!((filters.since, filters.until), (None, None));
    assert_eq!(filters.q.chars().count(), 256);
    assert_eq!(LogFilters::from_query("q=a+b%2").q, "a b%2");
}

#[test]
fn toggling_sources_narrows_from_all_and_returns_to_all() {
    let listed = [VmLogSource::Boot, VmLogSource::Mount, VmLogSource::Api];
    let mut filters = LogFilters::default();
    filters.toggle_source(VmLogSource::Api, &listed);
    assert_eq!(
        filters.sources,
        [VmLogSource::Boot, VmLogSource::Mount].into()
    );
    assert!(!filters.is_source_shown(VmLogSource::Api));
    assert_eq!(sources_label(&filters, &listed), "2 of 3 sources");
    filters.toggle_source(VmLogSource::Api, &listed);
    assert!(
        filters.sources.is_empty(),
        "every source selected means no source filter"
    );
    assert_eq!(sources_label(&filters, &listed), "All sources");
}

#[test]
fn the_sources_menu_lists_sources_present_or_selected() {
    let totals = VmLogSummary {
        by_source: [(VmLogSource::Boot, 3), (VmLogSource::Api, 0)].into(),
        ..Default::default()
    };
    let filters = LogFilters {
        sources: [VmLogSource::Shell].into(),
        ..Default::default()
    };
    assert_eq!(
        listed_sources(Some(&totals), &filters),
        [VmLogSource::Boot, VmLogSource::Shell]
    );
    assert_eq!(listed_sources(None, &filters), VmLogSource::ALL);
}

#[test]
fn lines_open_on_the_newest_page_and_tail_without_repeats() {
    let mut lines = LogLines::from_page(page(5..=9, Some(5)));
    assert_eq!(
        (lines.first_seq(), lines.last_seq(), lines.older()),
        (Some(5), Some(9), Some(5))
    );
    assert!(
        !lines.append(record(9)),
        "the backlog repeats the last read line"
    );
    assert!(lines.append(record(10)));
    let seqs = |order| {
        lines
            .ordered(order)
            .iter()
            .map(|r| r.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(seqs(VmLogOrder::Asc), [5, 6, 7, 8, 9, 10]);
    assert_eq!(seqs(VmLogOrder::Desc), [10, 9, 8, 7, 6, 5]);
    lines.prepend_older(page(1..=5, None));
    assert_eq!(
        (lines.first_seq(), lines.len(), lines.older()),
        (Some(1), 10, None)
    );
}

#[test]
fn a_long_tail_drops_the_oldest_lines_and_makes_them_loadable() {
    let mut lines = LogLines::from_page(page(1..=1, None));
    for seq in 2..=(MAX_LINES as u64 + 5) {
        lines.append(record(seq));
    }
    assert_eq!(lines.len(), MAX_LINES);
    assert_eq!(lines.first_seq(), Some(6));
    assert_eq!(lines.older(), Some(6));
}

#[test]
fn fields_render_verbatim() {
    let mut line = record(3);
    line.level = VmLogLevel::Error;
    line.fields = BTreeMap::from([
        ("action".into(), "replace-root-disk".into()),
        ("reason".into(), "VM is running".into()),
        ("token".into(), "[redacted]".into()),
        ("user".into(), "ci-bot".into()),
    ]);
    assert_eq!(
        inline_fields(&line),
        [
            ("action", "replace-root-disk"),
            ("reason", "VM is running"),
            ("token", "[redacted]")
        ]
    );
    assert_eq!(
        plain_line(&line),
        "21:33:02.008 ERR mount cache sync 3 action=replace-root-disk reason=VM is running token=[redacted] user=ci-bot"
    );
    assert_eq!(clock(-1), "23:59:59.999");
}

#[test]
fn search_matches_are_marked_ignoring_case() {
    assert_eq!(
        highlight("Cache sync: cache full", "CACHE"),
        [
            ("Cache", true),
            (" sync: ", false),
            ("cache", true),
            (" full", false)
        ]
    );
    assert_eq!(
        highlight("überall", "rall"),
        [("übe", false), ("rall", true)]
    );
    assert_eq!(highlight("plain", " "), [("plain", false)]);
}

#[test]
fn stream_events_parse_by_name() {
    let data = serde_json::to_string(&record(4)).unwrap();
    assert_eq!(
        TailEvent::parse("record", &data),
        Some(TailEvent::Record(Box::new(record(4))))
    );
    assert_eq!(TailEvent::parse("cleared", ""), Some(TailEvent::Cleared));
    assert_eq!(TailEvent::parse("reset", ""), Some(TailEvent::Reset));
    assert_eq!(TailEvent::parse("record", "{"), None);
    assert_eq!(TailEvent::parse("other", ""), None);
}
