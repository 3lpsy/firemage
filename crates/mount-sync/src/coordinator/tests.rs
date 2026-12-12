use super::*;

#[test]
fn unchanged_commit_publishes_pin_removal_before_collecting_content() {
    use sha2::{Digest, Sha256};

    for has_object in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let limits = Limits::default();
        let mut coordinator =
            Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
        let baseline = crate::Baseline::default();
        coordinator.baselines.put("vm", baseline.clone()).unwrap();
        let digest = Sha256::digest(b"staged content").into();
        let object = root.path().join("objects").join(hex::encode(digest));
        if has_object {
            std::fs::write(&object, b"staged content").unwrap();
            coordinator.object_bytes.set(b"staged content".len() as u64);
        }
        coordinator.journal.staging.insert(
            "vm".into(),
            crate::staging_pins::StagingPins {
                source_identity: None,
                guest_identity: None,
                generation: 0,
                plan_digest: [0; 32],
                digests: if has_object {
                    BTreeSet::from([digest])
                } else {
                    BTreeSet::new()
                },
            },
        );
        coordinator.persist().unwrap();
        assert!(
            Journal::load(root.path(), &limits)
                .unwrap()
                .staging
                .contains_key("vm")
        );
        coordinator
            .commit(
                "vm",
                Default::default(),
                Default::default(),
                None,
                0,
                Some(&baseline),
            )
            .unwrap();
        assert!(
            Journal::load(root.path(), &limits)
                .unwrap()
                .staging
                .is_empty()
        );
        assert!(!object.exists());
        drop(coordinator);
        let coordinator = Coordinator::open(root.path(), limits, ConflictPolicy::HostWins).unwrap();
        assert_eq!(coordinator.revision(), 0);
        assert!(coordinator.baselines.get("vm").unwrap().is_some());
        assert!(coordinator.journal.staging.is_empty());
    }
}

#[test]
fn failed_object_publication_barrier_cannot_publish_new_journal_state() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let mut coordinator =
        Coordinator::open(root.path(), limits.clone(), ConflictPolicy::HostWins).unwrap();
    let prior = Journal::load(root.path(), &limits).unwrap().revision;
    coordinator.journal.revision = prior + 1;
    coordinator.objects_dirty.set(true);
    std::fs::rename(root.path().join("objects"), root.path().join("unavailable")).unwrap();
    assert!(coordinator.persist().is_err());
    assert!(coordinator.objects_dirty.get());
    assert_eq!(Journal::load(root.path(), &limits).unwrap().revision, prior);
    std::fs::rename(root.path().join("unavailable"), root.path().join("objects")).unwrap();
    coordinator.persist().unwrap();
    assert!(!coordinator.objects_dirty.get());
    assert_eq!(
        Journal::load(root.path(), &limits).unwrap().revision,
        prior + 1
    );
}
