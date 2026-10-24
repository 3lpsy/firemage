mod support;
use firemage_mount_sync::{Coordinator, OperationContext};
use firemage_mount_types::{ConflictPolicy, Direction, Limits};
use std::{path::Path, time::Instant};
use support::Memory;

const ENTRIES: usize = 50_000;
const DIRECTORIES: [&str; 5] = [
    "packages",
    "packages/web-app",
    "packages/web-app/src",
    "packages/web-app/src/components",
    "packages/web-app/src/components/generated",
];

// Realistic monorepo depth: about 64-byte paths.
fn name(index: usize) -> String {
    format!("{}/component_{index:06}.tsx", DIRECTORIES[4])
}

fn tree(content: &[u8]) -> Memory {
    let mut memory = Memory::default();
    for directory in DIRECTORIES {
        memory = memory.directory(directory);
    }
    for index in 0..ENTRIES {
        memory.write(&name(index), content);
    }
    memory
}

#[test]
fn fifty_thousand_entries_with_two_attachments_persist() {
    let state = tempfile::tempdir().unwrap();
    let open = || Coordinator::open(state.path(), Limits::default(), ConflictPolicy::HostWins);
    let mut c = open().unwrap();
    let mut source = tree(b"original");
    let mut one = Memory::with_identity("one");
    let mut two = Memory::with_identity("two");
    sync_phase(
        "first-one",
        state.path(),
        &mut c,
        "one",
        &mut source,
        &mut one,
    );
    sync_phase(
        "first-two",
        state.path(),
        &mut c,
        "two",
        &mut source,
        &mut two,
    );
    // A guest-wide rewrite propagates to the host and the other attachment.
    for index in 0..ENTRIES {
        one.write(&name(index), b"rewritten");
    }
    sync_phase(
        "rewrite-one",
        state.path(),
        &mut c,
        "one",
        &mut source,
        &mut one,
    );
    sync_phase(
        "rewrite-two",
        state.path(),
        &mut c,
        "two",
        &mut source,
        &mut two,
    );
    drop(c);
    let mut c = open().unwrap();
    sync_phase(
        "reopen-one",
        state.path(),
        &mut c,
        "one",
        &mut source,
        &mut one,
    );
    assert_eq!(two.content(&name(42)), Some(&b"rewritten"[..]));
}

fn sync_phase(
    phase: &str,
    state: &Path,
    c: &mut Coordinator,
    id: &str,
    source: &mut Memory,
    guest: &mut Memory,
) {
    let started = Instant::now();
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    c.set_operation_context(Some(context.clone()));
    let result = c.synchronize(id, source, guest, Direction::Bidirectional);
    let allowance = context
        .deadline()
        .unwrap()
        .saturating_duration_since(started);
    let work = context.observed_work().unwrap();
    let journal: serde_json::Value =
        serde_json::from_slice(&std::fs::read(state.join("journal.json")).unwrap()).unwrap();
    let sequence = journal["settled"][id]["sequence"].as_u64().unwrap_or(0);
    use sha2::Digest;
    let owner = state
        .join("progress")
        .join(format!("{}.json", hex::encode(sha2::Sha256::digest(id))));
    let unresolved = std::fs::read(owner)
        .ok()
        .map(|bytes| {
            let owner: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            owner["uncertain_batch"].as_array().map_or(0, Vec::len) as u64
                + u64::from(owner.get("uncertain").is_some_and(|value| !value.is_null()))
        })
        .unwrap_or(0);
    eprintln!(
        "50k phase={phase} elapsed={:.2}s allowance={:.2}s observed_entries={} observed_bytes={} durable_intents={} durable_accepted={} state={}",
        started.elapsed().as_secs_f64(),
        allowance.as_secs_f64(),
        work.entries,
        work.bytes,
        (sequence + unresolved) / 2,
        (sequence - unresolved) / 2,
        state.display()
    );
    if result.is_err() {
        let evidence = std::env::temp_dir().join(format!("fm-50k-failure-{}", std::process::id()));
        std::fs::rename(state, &evidence).unwrap();
        eprintln!("50k retained evidence={}", evidence.display());
    }
    result.unwrap();
}
