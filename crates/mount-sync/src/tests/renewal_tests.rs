use crate::{
    Baseline, Coordinator, Side,
    progress::{Marker, Mutation, OwnerProgress},
};
use firemage_mount_types::{ConflictPolicy, Entry, EntryKind, Limits, RelativePath};

fn owner() -> OwnerProgress {
    OwnerProgress {
        attachment: "target".into(),
        source_identity: Some("source".into()),
        guest_identity: Some("guest".into()),
        generation: 1,
        marker: Marker {
            digest: [0; 32],
            sequence: 2,
            revision: 1,
        },
        source: [(RelativePath::new(b"deleted").unwrap(), None)]
            .into_iter()
            .collect(),
        guest: Default::default(),
        pins: Default::default(),
        uncertain: None,
        uncertain_batch: vec![Mutation {
            side: Side::Guest,
            path: RelativePath::new(b"pending").unwrap(),
            expected: None,
            desired: Some(Entry {
                kind: EntryKind::Directory,
                mode: 0o755,
                xattrs: Default::default(),
                hardlink: None,
                modified_ns: None,
            }),
            supplier: None,
        }],
        legacy_guest: false,
    }
}
#[test]
fn partial_generation_promotion_replays_without_dropping_durable_facts() {
    for promoted_record in [None, Some("owner"), Some("baseline")] {
        let root = tempfile::tempdir().unwrap();
        let open =
            || Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        let mut coordinator = open();
        coordinator.journal.source_identity = Some("source".into());
        coordinator.persist().unwrap();
        let mut baseline = Baseline {
            binding_generation: 1,
            guest_identity: Some("guest".into()),
            ..Default::default()
        };
        let mut progress = owner();
        if promoted_record == Some("owner") {
            progress.generation = 2;
        }
        if promoted_record == Some("baseline") {
            baseline.binding_generation = 2;
        }
        coordinator.progress.put_owner(progress).unwrap();
        coordinator.baselines.put("target", baseline).unwrap();
        coordinator
            .baselines
            .put(
                "sibling",
                Baseline {
                    binding_generation: 9,
                    ..Default::default()
                },
            )
            .unwrap();
        drop(coordinator);
        let mut coordinator = open();
        coordinator
            .renew_binding_generation("target", 1, 2)
            .unwrap();
        coordinator
            .renew_binding_generation("target", 1, 2)
            .unwrap();
        assert_eq!(
            coordinator
                .baselines
                .get("target")
                .unwrap()
                .unwrap()
                .binding_generation,
            2
        );
        assert_eq!(
            coordinator
                .baselines
                .get("sibling")
                .unwrap()
                .unwrap()
                .binding_generation,
            9
        );
        let progress = &coordinator.progress.owners["target"];
        assert_eq!(progress.generation, 2);
        assert_eq!(progress.source, owner().source);
        assert_eq!(progress.uncertain_batch, owner().uncertain_batch);
    }
}
#[test]
fn generation_renewal_validates_every_record_before_promotion() {
    for mismatch in ["source", "guest", "generation", "baseline", "active"] {
        let root = tempfile::tempdir().unwrap();
        let mut coordinator =
            Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        coordinator.journal.source_identity = Some("source".into());
        let baseline = Baseline {
            binding_generation: if mismatch == "baseline" { 7 } else { 1 },
            guest_identity: Some("guest".into()),
            ..Default::default()
        };
        coordinator.baselines.put("target", baseline).unwrap();
        if mismatch == "active" {
            coordinator.set_binding_generation("target", 7);
        }
        let mut progress = owner();
        match mismatch {
            "source" => progress.source_identity = Some("other-source".into()),
            "guest" => progress.guest_identity = Some("other-guest".into()),
            "generation" => progress.generation = 7,
            _ => {}
        }
        coordinator.progress.put_owner(progress).unwrap();
        assert!(
            coordinator
                .renew_binding_generation("target", 1, 2)
                .is_err()
        );
        assert_eq!(
            coordinator
                .baselines
                .get("target")
                .unwrap()
                .unwrap()
                .binding_generation,
            if mismatch == "baseline" { 7 } else { 1 }
        );
        assert_eq!(
            coordinator.progress.owners["target"].generation,
            if mismatch == "generation" { 7 } else { 1 }
        );
    }
}

#[test]
fn renewal_leaves_older_comparisons_unused_after_an_unfinished_config_edit() {
    for (baseline_generation, owner_generation) in [(1, 1), (1, 2), (2, 1)] {
        let root = tempfile::tempdir().unwrap();
        let open =
            || Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
        let mut coordinator = open();
        coordinator.journal.source_identity = Some("source".into());
        coordinator.persist().unwrap();
        coordinator.set_binding_generation("target", 1);
        let baseline = Baseline {
            binding_generation: baseline_generation,
            guest_identity: Some(
                if baseline_generation == 1 {
                    "old-guest"
                } else {
                    "guest"
                }
                .into(),
            ),
            ..Default::default()
        };
        coordinator.baselines.put("target", baseline).unwrap();
        let mut progress = owner();
        progress.generation = owner_generation;
        if owner_generation == 1 {
            progress.source_identity = Some("old-source".into());
            progress.guest_identity = Some("older-guest".into());
        }
        coordinator.progress.put_owner(progress).unwrap();
        coordinator
            .renew_binding_generation("target", 2, 3)
            .unwrap();
        drop(coordinator);
        let mut coordinator = open();
        coordinator
            .renew_binding_generation("target", 2, 3)
            .unwrap();
        assert_eq!(coordinator.generations_for("target"), 3);
        assert_eq!(
            coordinator
                .baselines
                .get("target")
                .unwrap()
                .unwrap()
                .binding_generation,
            if baseline_generation == 1 { 1 } else { 3 }
        );
        let progress = &coordinator.progress.owners["target"];
        assert_eq!(
            progress.generation,
            if owner_generation == 1 { 1 } else { 3 }
        );
        assert_eq!(progress.source, owner().source);
        assert_eq!(progress.uncertain_batch, owner().uncertain_batch);
    }
}

#[test]
fn renewal_settles_older_accepted_source_writes_before_excluding_their_comparisons() {
    use crate::progress::{ActivePlan, Event, Observation};
    let root = tempfile::tempdir().unwrap();
    let open =
        || Coordinator::open(root.path(), Limits::default(), ConflictPolicy::HostWins).unwrap();
    let mut coordinator = open();
    coordinator.journal.source_identity = Some("source".into());
    coordinator.persist().unwrap();
    let mutation = owner().uncertain_batch.remove(0);
    let entry = mutation.desired.unwrap();
    let path = mutation.path;
    let guest: firemage_mount_types::Manifest =
        [(path.clone(), entry.clone())].into_iter().collect();
    coordinator
        .progress
        .start(ActivePlan {
            version: 2,
            source_topology: Default::default(),
            attachment: "target".into(),
            source_identity: Some("source".into()),
            guest_identity: Some("guest".into()),
            generation: 1,
            epoch: 7,
            prior_revision: 0,
            revision: 1,
            baseline: None,
            source: Default::default(),
            guest: guest.clone(),
            desired_source: guest.clone(),
            desired_guest: guest,
            decisions: Vec::new(),
            operations: vec![Mutation {
                side: Side::Source,
                path: path.clone(),
                expected: None,
                desired: Some(entry.clone()),
                supplier: Some(Observation {
                    side: Side::Guest,
                    path: path.clone(),
                    entry: Some(entry.clone()),
                }),
            }],
        })
        .unwrap();
    coordinator
        .progress
        .append(Event::Intent { index: 0 })
        .unwrap();
    coordinator
        .progress
        .append(Event::Accepted {
            index: 0,
            entry: Some(entry.clone()),
        })
        .unwrap();
    drop(coordinator);
    let mut coordinator = open();
    coordinator
        .renew_binding_generation("target", 2, 3)
        .unwrap();
    coordinator
        .renew_binding_generation("target", 2, 3)
        .unwrap();
    assert!(coordinator.progress.active.is_none());
    assert_eq!(coordinator.progress.owners["target"].generation, 1);
    assert_eq!(
        coordinator.progress.owners["target"].source[&path],
        Some(entry.clone())
    );
    assert_eq!(coordinator.journal.source_head[&path], entry);
    assert_eq!(coordinator.journal.origins[&path], "target");
    assert_eq!(coordinator.revision(), 1);
}
