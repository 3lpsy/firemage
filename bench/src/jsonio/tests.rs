use super::*;
use serde_json::json;

#[test]
fn probe_lines_refuse_duplicates_constants_and_non_objects() {
    let line = json_line(b"{\"id\":\"1\",\"ok\":true}\n", 64).unwrap();
    assert_eq!(line["ok"], json!(true));
    assert!(
        json_line(b"{\"id\":\"1\",\"id\":\"2\"}\n", 64)
            .unwrap_err()
            .message
            .contains("duplicate")
    );
    assert!(json_line(b"{\"value\":NaN}\n", 64).is_err());
    assert!(
        json_line(b"[1]\n", 64)
            .unwrap_err()
            .message
            .contains("object")
    );
    assert!(json_line(b"{\"id\":\"1\"}", 64).is_err());
    assert!(json_line(b"{\"id\":\"123456789\"}\n", 8).is_err());
}

#[test]
fn reports_are_bounded_sorted_and_atomic() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.json");
    atomic_json(&path, &json!({"b": 1, "a": [2]}), 64).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\":[2],\"b\":1}");
    assert!(atomic_json(&path, &json!({"a": "x".repeat(100)}), 64).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\":[2],\"b\":1}");
    assert!(read_bounded(&path, 4).is_err());
}
