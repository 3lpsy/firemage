use super::*;
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Baseline, Coordinator, Decision, Endpoint, Side, SourceTopology};
use firemage_mount_types::{ConflictPolicy, Direction, Manifest, Permissions};
use serde::Serialize;
use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

// Preserve the old field order as well as the absent topology in the plan's digest.
#[derive(Serialize)]
struct LegacyPlan {
    version: u32,
    attachment: String,
    source_identity: Option<String>,
    guest_identity: Option<String>,
    generation: u64,
    epoch: u64,
    prior_revision: u64,
    revision: u64,
    baseline: Option<Baseline>,
    source: Manifest,
    guest: Manifest,
    desired_source: Manifest,
    desired_guest: Manifest,
    decisions: Vec<Decision>,
    operations: Vec<LegacyMutation>,
}

#[derive(Serialize)]
struct LegacyMutation {
    side: Side,
    path: RelativePath,
    expected: Option<Entry>,
    desired: Option<Entry>,
    supplier: Option<LegacyObservation>,
}

#[derive(Serialize)]
struct LegacyObservation {
    side: Side,
    path: RelativePath,
    entry: Option<Entry>,
}

fn private_write(path: &Path, bytes: &[u8]) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.write_all(bytes).unwrap();
    file.sync_all().unwrap();
}

fn deletion_log() -> Vec<u8> {
    let mut log = Vec::new();
    for (index, data) in [
        br#"{"type":"intent","index":0}"#.as_slice(),
        br#"{"type":"accepted","index":0,"entry":null}"#.as_slice(),
    ]
    .into_iter()
    .enumerate()
    {
        let sequence = (index as u64 + 1).to_be_bytes();
        let mut hash = Sha256::new();
        hash.update(sequence);
        hash.update(data);
        log.extend_from_slice(&(data.len() as u32).to_be_bytes());
        log.extend_from_slice(&sequence);
        log.extend_from_slice(&hash.finalize());
        log.extend_from_slice(data);
    }
    log
}

fn old_owner_facts(path: &Path, plan: &LegacyPlan) {
    let mut owner: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    for name in ["b", "c"] {
        let path = RelativePath::new(name.as_bytes()).unwrap();
        owner["source"][hex::encode(name)] =
            serde_json::to_value(&plan.desired_source[&path]).unwrap();
    }
    private_write(path, &serde_json::to_vec(&owner).unwrap());
}

#[tokio::test]
async fn legacy_s3_deletion_reopens_with_original_digest_and_preserves_surviving_links() {
    for boundary in ["before-settlement", "after-owner", "after-journal"] {
        let (mut storage, server) = storage().await;
        storage.ensure_namespace().await.unwrap();
        storage.verify_capabilities().await.unwrap();
        tokio::task::spawn_blocking(move || {
            let root = tempfile::tempdir().unwrap();
            let guest = root.path().join("guest");
            fs::create_dir(&guest).unwrap();
            fs::write(guest.join("a"), b"shared").unwrap();
            for name in ["b", "c"] {
                fs::hard_link(guest.join("a"), guest.join(name)).unwrap();
            }
            let mut vm = FilesystemEndpoint::open(
                &guest, Limits::default(), Permissions::default(),
            ).unwrap().with_root_identity().unwrap();
            let mut source = S3Endpoint::new(storage).unwrap();
            let state = root.path().join("state");
            let open = || {
                let mut coordinator = Coordinator::open(
                    &state, Limits::default(), ConflictPolicy::HostWins,
                ).unwrap();
                coordinator.set_source_topology(SourceTopology::Objects);
                coordinator
            };
            let mut coordinator = open();
            coordinator.synchronize("vm", &mut source, &mut vm, Direction::Bidirectional).unwrap();
            let before = source.scan().unwrap();
            let baseline = Baseline {
                revision: coordinator.revision(),
                source: before.clone(),
                guest: vm.scan().unwrap(),
                guest_identity: vm.tree_identity().map(str::to_owned),
                ..Default::default()
            };
            fs::remove_file(guest.join("a")).unwrap();
            let after = vm.scan().unwrap();
            let a = RelativePath::new(b"a").unwrap();
            let plan = LegacyPlan {
                version: 2,
                attachment: "vm".into(),
                source_identity: None,
                guest_identity: baseline.guest_identity.clone(),
                generation: 0,
                epoch: vm.session_epoch(),
                prior_revision: coordinator.revision(),
                revision: coordinator.revision() + 1,
                decisions: firemage_mount_sync::reconcile(
                    &before, &after, Some(&baseline), ConflictPolicy::HostWins, Direction::Bidirectional,
                ),
                baseline: Some(baseline),
                source: before.clone(),
                guest: after.clone(),
                desired_source: after.clone(),
                desired_guest: after,
                operations: vec![LegacyMutation {
                    side: Side::Source,
                    path: a.clone(),
                    expected: Some(before[&a].clone()),
                    desired: None,
                    supplier: Some(LegacyObservation { side: Side::Guest, path: a.clone(), entry: None }),
                }],
            };
            drop(coordinator);
            let encoded = serde_json::to_vec(&plan).unwrap();
            let digest: [u8; 32] = Sha256::digest(&encoded).into();
            let log = deletion_log();
            assert!(!String::from_utf8_lossy(&encoded).contains("source_topology"));
            source.remove(&a, &before[&a]).unwrap();
            private_write(&state.join("progress/active.json"), &encoded);
            private_write(&state.join("progress/active.log"), &log);
            let mut journal: serde_json::Value = serde_json::from_slice(&fs::read(state.join("journal.json")).unwrap()).unwrap();
            journal["pending"] = serde_json::json!({
                "revision": plan.revision, "attachment": "vm", "progress_digest": digest, "pinned": [],
            });
            private_write(&state.join("journal.json"), &serde_json::to_vec(&journal).unwrap());

            let mut coordinator = open();
            let owner_path = state.join(format!("progress/{}.json", hex::encode(Sha256::digest(b"vm"))));
            if boundary == "after-owner" {
                fs::create_dir(state.join("journal.next")).unwrap();
                assert!(coordinator.ensure_source_identity(None, false).is_err());
                assert!(owner_path.exists());
                fs::remove_dir(state.join("journal.next")).unwrap();
                drop(coordinator);
                old_owner_facts(&owner_path, &plan);
                coordinator = open();
            } else if boundary == "after-journal" {
                coordinator.ensure_source_identity(None, false).unwrap();
                drop(coordinator);
                // Recreate old settlement writes with their original digest, before plan retirement.
                old_owner_facts(&owner_path, &plan);
                let mut journal: serde_json::Value = serde_json::from_slice(&fs::read(state.join("journal.json")).unwrap()).unwrap();
                journal["source_head"] = serde_json::to_value(&plan.desired_source).unwrap();
                private_write(&state.join("journal.json"), &serde_json::to_vec(&journal).unwrap());
                private_write(&state.join("progress/active.json"), &encoded);
                private_write(&state.join("progress/active.log"), &log);
                coordinator = open();
            }
            assert_eq!(fs::read(state.join("progress/active.json")).unwrap(), encoded);
            assert_eq!(fs::read(state.join("progress/active.log")).unwrap(), log);
            coordinator.ensure_source_identity(None, false).unwrap();
            let owner: serde_json::Value = serde_json::from_slice(&fs::read(owner_path).unwrap()).unwrap();
            assert_eq!(owner["marker"]["digest"], serde_json::json!(digest));
            assert_eq!(owner["marker"]["sequence"], 2);
            let actual = source.scan().unwrap();
            for name in ["b", "c"] {
                let path = RelativePath::new(name.as_bytes()).unwrap();
                assert!(actual[&path].hardlink.is_none());
                assert_eq!(owner["source"][hex::encode(name)], serde_json::to_value(&actual[&path]).unwrap());
            }
            let journal: serde_json::Value = serde_json::from_slice(&fs::read(state.join("journal.json")).unwrap()).unwrap();
            assert!(journal["pending"].is_null());
            assert_eq!(journal["settled"]["vm"]["digest"], serde_json::json!(digest));
            assert_eq!(journal["source_head"], serde_json::to_value(&actual).unwrap());
            drop(coordinator);
            let mut coordinator = open();
            for _ in 0..2 {
                coordinator.synchronize("vm", &mut source, &mut vm, Direction::Bidirectional).unwrap();
                assert_eq!(source.scan().unwrap(), vm.scan().unwrap());
                assert_eq!(fs::metadata(guest.join("b")).unwrap().ino(), fs::metadata(guest.join("c")).unwrap().ino());
            }
            fs::write(guest.join("b"), b"updated-shared-content").unwrap();
            assert_eq!(fs::read(guest.join("c")).unwrap(), b"updated-shared-content");
        }).await.unwrap();
        server.abort();
    }
}
