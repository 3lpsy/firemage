#[test]
fn unbounded_certificate_validity_does_not_reach_javascript_dates() {
    assert_eq!(super::certificate_time(i64::MAX, true), "No expiration");
    assert_eq!(
        super::certificate_time(i64::MAX, false),
        "Outside supported date range"
    );
    assert_eq!(
        super::certificate_time(i64::MIN, false),
        "Outside supported date range"
    );
}
