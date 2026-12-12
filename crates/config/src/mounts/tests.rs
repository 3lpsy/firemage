use super::MountHostPolicy;

#[test]
fn worker_address_space_is_host_controlled_and_bounded() {
    let mut policy = MountHostPolicy::default();
    assert_eq!(policy.worker_address_space_mib(), 2048);
    for mib in [512, 2048, 65536] {
        policy.worker_address_space_mib = Some(mib);
        assert!(policy.validate().is_ok());
    }
    for mib in [0, 511, 65537, u64::MAX] {
        policy.worker_address_space_mib = Some(mib);
        assert!(policy.validate().is_err());
    }
}

#[test]
fn audit_interval_defaults_to_five_minutes_and_is_bounded() {
    let mut policy = MountHostPolicy::default();
    assert_eq!(policy.audit_interval().as_secs(), 300);
    for seconds in [30, 600, 86_400] {
        policy.audit_interval_seconds = Some(seconds);
        assert!(policy.validate().is_ok());
        assert_eq!(policy.audit_interval().as_secs(), seconds);
    }
    for seconds in [0, 29, 86_401] {
        policy.audit_interval_seconds = Some(seconds);
        assert!(policy.validate().is_err());
    }
}
