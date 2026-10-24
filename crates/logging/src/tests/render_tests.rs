use super::*;

/// Every character Python's `str.splitlines` breaks on.
const BREAKS: [&str; 11] = [
    "\n", "\r\n", "\r", "\u{0b}", "\u{0c}", "\u{1c}", "\u{1d}", "\u{1e}", "\u{85}", "\u{2028}",
    "\u{2029}",
];

#[test]
fn every_line_break_continues_indented() {
    for brk in BREAKS {
        let event = format!(" WARN firemage: failed{brk}{{\"injected\":true}}\n");
        let rendered = render(event.as_bytes(), "");
        assert_eq!(
            rendered, " WARN firemage: failed\n  {\"injected\":true}\n",
            "{brk:?}"
        );
        assert!(
            rendered
                .split(is_line_break)
                .all(|line| !line.starts_with('{')),
            "{brk:?}"
        );
    }
}

#[test]
fn journal_prefix_marks_every_physical_line() {
    assert_eq!(render(b"a\nb\n", "<4>"), "<4>a\n<4>  b\n");
    assert_eq!(render(b"single", "<6>"), "<6>single\n");
}

#[test]
fn credentials_are_scrubbed_in_both_formats() {
    const SENTINEL: &str = "sentinel-0123456789abcdef";
    let text = format!("GET https://h.test/x?token={SENTINEL} Bearer {SENTINEL}\n");
    assert!(!render(text.as_bytes(), "").contains(SENTINEL));
    let json = format!("{{\"url\":\"https://h.test/x?token={SENTINEL}\"}}\n");
    assert!(!render_json(json.as_bytes()).contains(SENTINEL));
}

#[test]
fn json_lines_stay_one_parseable_line() {
    let rendered = render_json("{\"message\":\"a\u{2028}b\u{85}c\"}\n".as_bytes());
    assert_eq!(rendered.lines().count(), 1, "{rendered}");
    let value: serde_json::Value = serde_json::from_str(&rendered).unwrap();
    assert_eq!(value["message"], "a\u{2028}b\u{85}c");
}

struct Collect<'a>(&'a mut Vec<Vec<u8>>);

impl Sink for Collect<'_> {
    fn write_event(&mut self, event: &[u8]) {
        self.0.push(event.to_vec());
    }
}

#[test]
fn writers_deliver_one_whole_event_on_drop() {
    let mut events = Vec::new();
    {
        let mut writer = EventWriter::new(Collect(&mut events));
        writer.write_all(b"first ").unwrap();
        writer.write_all(b"second\n").unwrap();
    }
    drop(EventWriter::new(Collect(&mut events)));
    assert_eq!(events, vec![b"first second\n".to_vec()]);
}
