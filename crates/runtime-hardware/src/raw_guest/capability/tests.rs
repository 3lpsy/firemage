use super::*;

fn row() -> Model {
    Model {
        id: uuid::Uuid::new_v4().to_string(),
        owner_id: "owner".into(),
        name: "vm".into(),
        spec: "{}".into(),
        state: "running".into(),
        error: None,
        socket: "/unused".into(),
        pid: Some(42),
        process_start: Some("boot:1".into()),
    }
}

#[test]
fn cold_helper_failure_expires_before_confirmed_capabilities() {
    let cache = GuestUsb::default();
    let cold = row();
    let present = row();
    let unsupported = row();
    cache
        .cell(&cold)
        .unwrap()
        .set(CachedCapability::retry("helper is starting"))
        .ok()
        .unwrap();
    cache
        .cell(&present)
        .unwrap()
        .set(CachedCapability::confirmed(HardwareCapability {
            state: HardwareState::Present,
            reason: None,
            ..unavailable("")
        }))
        .ok()
        .unwrap();
    cache
        .cell(&unsupported)
        .unwrap()
        .set(CachedCapability::confirmed(unavailable(
            "kernel has no VHCI",
        )))
        .ok()
        .unwrap();
    let now = Instant::now();
    let entries = cache.entries.lock().unwrap();
    assert!(entries[&cold.id].is_fresh(now + Duration::from_secs(4)));
    assert!(!entries[&cold.id].is_fresh(now + Duration::from_secs(6)));
    for id in [&present.id, &unsupported.id] {
        assert!(entries[id].is_fresh(now + Duration::from_secs(29)));
        assert!(!entries[id].is_fresh(now + Duration::from_secs(31)));
    }
}

#[tokio::test]
async fn expired_startup_result_allows_one_fresh_probe_of_the_same_boot() {
    let cache = GuestUsb::default();
    let row = row();
    let previous = cache.cell(&row).unwrap();
    let expired = CachedCapability {
        expires: Instant::now() - Duration::from_secs(1),
        ..CachedCapability::retry("helper is starting")
    };
    assert!(previous.set(expired).is_ok());
    let first = cache.cell(&row).unwrap();
    let second = cache.cell(&row).unwrap();
    assert!(!Arc::ptr_eq(&previous, &first));
    assert!(Arc::ptr_eq(&first, &second));
    let probes = std::sync::atomic::AtomicUsize::new(0);
    let probe = || async {
        probes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        tokio::task::yield_now().await;
        CachedCapability::confirmed(HardwareCapability {
            state: HardwareState::Present,
            reason: None,
            ..unavailable("")
        })
    };
    let (left, right) = tokio::join!(first.get_or_init(probe), second.get_or_init(probe));
    assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(left.capability.state, HardwareState::Present);
    assert_eq!(right.capability.state, HardwareState::Present);
}
