use super::*;
use firemage_mount_types::{Limits, SyncMetrics};

#[test]
fn pipeline_staging_credit_counts_only_verified_members_while_retaining_actual_io() {
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    context.set_phase(SyncPhase::Staging);
    context.plan_pipeline_staging_bytes(100);
    context.record_payload(30);
    assert_eq!(context.activity().unwrap().metrics.staging_bytes_ready, 0);
    context.set_staging_ready(20);
    context.record_payload(10);
    let activity = context.activity().unwrap();
    assert_eq!(activity.metrics.staging_bytes_ready, 20);
    assert_eq!(activity.bytes_staged, 40);
    context.plan_staging_bytes(100);
    context.record_payload(5);
    assert_eq!(context.activity().unwrap().metrics.staging_bytes_ready, 5);
}

#[test]
fn batch_pack_and_first_effect_metrics_keep_distinct_meanings_and_omit_defaults() {
    let empty = serde_json::to_value(SyncMetrics::default()).unwrap();
    for name in [
        "destination_batch_operations",
        "destination_batch_parent_flushes",
        "first_durable_effect_ns",
        "recovery_packs_created",
        "recovery_pack_members",
        "recovery_pack_file_flushes",
        "recovery_pack_evacuated_bytes",
        "recovery_store_bytes",
    ] {
        assert!(empty.get(name).is_none());
    }
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    context.record_destination_batch(3, 1);
    context.record_recovery_pack(4);
    context.record_recovery_pack_flush();
    context.record_recovery_pack(2);
    context.record_recovery_pack_flush();
    context.record_recovery_pack_evacuation(9);
    context.set_recovery_store_bytes(40);
    context.set_recovery_store_bytes(20);
    context.record_first_durable_effect();
    let first = context
        .activity()
        .unwrap()
        .metrics
        .first_durable_effect_ns
        .unwrap();
    context.record_first_durable_effect();
    let metrics = context.activity().unwrap().metrics;
    assert_eq!(metrics.destination_batch_operations, 3);
    assert_eq!(metrics.destination_batch_parent_flushes, 1);
    assert_eq!(metrics.recovery_packs_created, 2);
    assert_eq!(metrics.recovery_pack_members, 6);
    assert_eq!(metrics.recovery_pack_file_flushes, 2);
    assert_eq!(metrics.recovery_pack_evacuated_bytes, 9);
    assert_eq!(metrics.recovery_store_bytes, 20);
    assert_eq!(metrics.first_durable_effect_ns, Some(first));
    assert_eq!(metrics.object_directory_flushes, 0);
    assert!(!metrics.is_empty());
}
