use super::*;
#[test]
fn aggregate_budget_counts_both_directions_and_small_packets() {
    let mut budget = Budget::default();
    assert!(budget.is_within_rate(100, 256));
    assert!(budget.is_within_rate(100, 256));
    assert!(!budget.is_within_rate(1, 256));
    budget.started -= std::time::Duration::from_secs(1);
    assert!(budget.is_within_rate(1, 256));
}
