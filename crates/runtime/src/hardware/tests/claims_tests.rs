use super::*;

fn key() -> DeviceKey {
    DeviceKey {
        boot: Uuid::new_v4(),
        bus_id: "1-2".into(),
        bus: 1,
        device: 2,
        inode: 1,
        filesystem: 1,
        descriptor_sha256: "a".repeat(64),
        serial: Some("serial".into()),
    }
}

#[test]
fn raw_and_shared_service_claims_exclude_each_other_in_both_orders() {
    let claims = Claims::default();
    let key = key();
    let id = Uuid::new_v4();
    let one = claims.services(std::slice::from_ref(&key)).unwrap();
    let two = claims.services(std::slice::from_ref(&key)).unwrap();
    assert!(claims.raw(&key, id).is_err());
    drop(one);
    assert!(claims.raw(&key, id).is_err());
    drop(two);
    claims.raw(&key, id).unwrap();
    assert!(claims.raw(&key, Uuid::new_v4()).is_err());
    assert!(claims.services(std::slice::from_ref(&key)).is_err());
    claims.release_raw(&key, Uuid::new_v4());
    assert!(claims.services(std::slice::from_ref(&key)).is_err());
    claims.release_raw(&key, id);
    assert!(claims.services(&[key]).is_ok());
}

#[test]
fn pending_claim_cancellation_releases_only_before_journal_handoff() {
    let claims = Claims::default();
    let key = key();
    let id = Uuid::new_v4();
    let pending = claims.pending_raw(&key, id).unwrap();
    assert!(claims.services(std::slice::from_ref(&key)).is_err());
    drop(pending);
    assert!(claims.services(std::slice::from_ref(&key)).is_ok());
    claims.pending_raw(&key, id).unwrap().journaled();
    assert!(claims.services(std::slice::from_ref(&key)).is_err());
    claims.release_raw(&key, id);
}
