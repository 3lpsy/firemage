use super::*;
#[test]
fn control_bytes_are_bounded_before_json_decoding() {
    let mut budget = ReceiveBudget::new(1024, 1);
    assert!(budget.charge(32 * 1024).is_ok());
    assert!(budget.charge(32 * 1024).is_ok());
    assert!(budget.charge(32 * 1024).is_err());
}
