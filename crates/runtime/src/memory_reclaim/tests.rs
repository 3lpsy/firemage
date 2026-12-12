use super::*;
use serde_json::json;

#[test]
fn reclaim_device_is_exact_and_cannot_be_inflated_through_raw_requests() {
    let mut spec: VmSpec =
        serde_json::from_value(json!({"name":"vm", "memory_management":{"reclaim":true}})).unwrap();
    let expected = configuration();
    ensure_configuration(&expected, &spec).unwrap();
    for (field, value) in [
        ("amount_mib", json!(1)),
        ("free_page_reporting", json!(false)),
        ("free_page_hinting", json!(true)),
        ("deflate_on_oom", json!(false)),
        ("stats_polling_interval_s", json!(10)),
    ] {
        let mut changed = expected.clone();
        changed[field] = value;
        assert!(ensure_configuration(&changed, &spec).is_err(), "{field}");
    }
    for path in ["/balloon", "/balloon/statistics", "/balloon/hinting/start"] {
        let mut input: RawRequest =
            serde_json::from_value(json!({"method":"GET", "path":path})).unwrap();
        ensure_raw_request(&spec, &input).unwrap();
        input.method = "PATCH".into();
        assert!(ensure_raw_request(&spec, &input).is_err());
        spec.memory_management.reclaim = false;
        ensure_raw_request(&spec, &input).unwrap();
        spec.memory_management.reclaim = true;
    }
    spec.memory_management.reclaim = false;
    ensure_configuration(&Value::Null, &spec).unwrap();
    assert!(ensure_configuration(&expected, &spec).is_err());
}
