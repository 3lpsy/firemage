use crate::{VmLogNotice, VmLogs};
use firemage_vm_log_layer::VmLogSink;
use firemage_wire_vm_log::{
    VmId, VmLogFilter, VmLogLevel, VmLogOrder, VmLogQuery, VmLogRecord, VmLogSource,
};
use std::collections::BTreeMap;

fn vm(n: u8) -> VmId {
    VmId::parse(&format!("0a1b2c3d-0000-4000-8000-0000000000{n:02x}")).unwrap()
}

fn record(at: i64, level: VmLogLevel, source: VmLogSource, message: &str) -> VmLogRecord {
    VmLogRecord {
        seq: 0,
        at,
        level,
        source,
        message: message.into(),
        fields: BTreeMap::new(),
    }
}

fn filter(query: VmLogQuery) -> VmLogFilter {
    query.validate().unwrap()
}

fn messages(store: &VmLogs, vm: &VmId, query: VmLogQuery) -> Vec<String> {
    store
        .query(vm, &filter(query))
        .unwrap()
        .records
        .into_iter()
        .map(|record| record.message)
        .collect()
}

#[test]
fn records_are_numbered_per_vm_and_survive_a_restart() {
    let root = tempfile::tempdir().unwrap();
    let store = VmLogs::new(root.path().to_owned());
    for n in 0..3 {
        let message = format!("a{n}");
        store
            .append(
                &vm(1),
                record(n, VmLogLevel::Info, VmLogSource::Boot, &message),
            )
            .unwrap();
    }
    store
        .append(&vm(2), record(0, VmLogLevel::Info, VmLogSource::Boot, "b0"))
        .unwrap();
    // A crash mid-write leaves a torn line; reopening cuts it and keeps counting.
    let segment = std::fs::read_dir(root.path().join(vm(1).as_str()))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(
        &segment,
        [std::fs::read(&segment).unwrap(), b"{\"seq\":4,".to_vec()].concat(),
    )
    .unwrap();
    let reopened = VmLogs::new(root.path().to_owned());
    reopened
        .append(&vm(1), record(9, VmLogLevel::Warn, VmLogSource::Boot, "a3"))
        .unwrap();
    let page = reopened
        .query(
            &vm(1),
            &filter(VmLogQuery {
                order: Some(VmLogOrder::Asc),
                ..Default::default()
            }),
        )
        .unwrap();
    let seqs: Vec<_> = page
        .records
        .iter()
        .map(|r| (r.seq, r.message.as_str()))
        .collect();
    assert_eq!(seqs, vec![(1, "a0"), (2, "a1"), (3, "a2"), (4, "a3")]);
    assert_eq!(
        messages(&reopened, &vm(2), VmLogQuery::default()),
        vec!["b0"]
    );
}

#[test]
fn rotation_keeps_each_vm_under_its_cap() {
    let root = tempfile::tempdir().unwrap();
    let store = VmLogs::with_limits(root.path().to_owned(), 4096, 1024);
    let body = "x".repeat(200);
    for n in 0..200 {
        store
            .append(
                &vm(1),
                record(n, VmLogLevel::Info, VmLogSource::Mount, &body),
            )
            .unwrap();
    }
    let directory = root.path().join(vm(1).as_str());
    let on_disk: u64 = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    let page = store.query(&vm(1), &filter(VmLogQuery::default())).unwrap();
    assert!(on_disk <= 4096, "{on_disk} bytes on disk");
    assert_eq!(page.bytes, on_disk);
    // The newest records stay, numbered contiguously up to the last append.
    assert_eq!(page.records.first().unwrap().seq, 200);
    let oldest = store
        .query(
            &vm(1),
            &filter(VmLogQuery {
                order: Some(VmLogOrder::Asc),
                limit: Some(1),
                ..Default::default()
            }),
        )
        .unwrap();
    assert!(oldest.records[0].seq > 150);
}

#[test]
fn filters_order_and_cursors_page_through_segments() {
    let root = tempfile::tempdir().unwrap();
    let store = VmLogs::with_limits(root.path().to_owned(), 1 << 20, 512);
    let levels = [
        VmLogLevel::Debug,
        VmLogLevel::Info,
        VmLogLevel::Warn,
        VmLogLevel::Error,
    ];
    for n in 0..40i64 {
        let source = if n % 2 == 0 {
            VmLogSource::Mount
        } else {
            VmLogSource::Network
        };
        let message = format!("event {n} {}", if n % 5 == 0 { "Cache" } else { "other" });
        store
            .append(
                &vm(1),
                record(1000 + n, levels[n as usize % 4], source, &message),
            )
            .unwrap();
    }
    let warn_mounts = VmLogQuery {
        source: Some("mount".into()),
        level: Some(VmLogLevel::Warn),
        ..Default::default()
    };
    // n even and n % 4 in {2, 3}: n % 4 == 2.
    let expected: Vec<String> = (0..40)
        .rev()
        .filter(|n| n % 4 == 2)
        .map(|n| format!("event {n} {}", if n % 5 == 0 { "Cache" } else { "other" }))
        .collect();
    assert_eq!(messages(&store, &vm(1), warn_mounts.clone()), expected);
    // Pages of 3, newest first, joined through `next`, give the same list.
    let mut joined = Vec::new();
    let mut before = None;
    loop {
        let page = store
            .query(
                &vm(1),
                &filter(VmLogQuery {
                    limit: Some(3),
                    before,
                    ..warn_mounts.clone()
                }),
            )
            .unwrap();
        joined.extend(page.records.into_iter().map(|record| record.message));
        match page.next {
            Some(next) => before = Some(next),
            None => break,
        }
    }
    assert_eq!(joined, expected);
    let ascending = messages(
        &store,
        &vm(1),
        VmLogQuery {
            order: Some(VmLogOrder::Asc),
            after: Some(30),
            q: Some("cache".into()),
            since: Some(1000),
            until: Some(1036),
            ..Default::default()
        },
    );
    assert_eq!(ascending, vec!["event 30 Cache", "event 35 Cache"]);
    let summary = store
        .summary(
            &vm(1),
            &filter(VmLogQuery {
                source: Some("mount".into()),
                level: Some(VmLogLevel::Error),
                ..Default::default()
            }),
        )
        .unwrap();
    assert_eq!(summary.total, 0);
    assert_eq!(summary.by_level[&VmLogLevel::Warn], 10);
    assert_eq!(summary.by_source[&VmLogSource::Network], 10);
}

#[test]
fn clear_empties_the_log_and_keeps_numbering() {
    let root = tempfile::tempdir().unwrap();
    let store = VmLogs::new(root.path().to_owned());
    let mut notices = store.subscribe();
    for n in 0..3 {
        store
            .append(
                &vm(1),
                record(n, VmLogLevel::Info, VmLogSource::Api, "before"),
            )
            .unwrap();
    }
    assert!(store.clear(&vm(1)).unwrap() > 0);
    assert!(messages(&store, &vm(1), VmLogQuery::default()).is_empty());
    store
        .append(
            &vm(1),
            record(5, VmLogLevel::Info, VmLogSource::Api, "after"),
        )
        .unwrap();
    let page = store.query(&vm(1), &filter(VmLogQuery::default())).unwrap();
    assert_eq!(page.records[0].seq, 4);
    let mut kinds = Vec::new();
    while let Ok(notice) = notices.try_recv() {
        kinds.push(match notice {
            VmLogNotice::Record(_, record) => record.message.clone(),
            VmLogNotice::Cleared(_) => "cleared".into(),
            VmLogNotice::Purged(_) => "purged".into(),
        });
    }
    assert_eq!(
        kinds,
        vec!["before", "before", "before", "cleared", "after"]
    );
}

#[test]
fn purge_deletes_the_log_and_drops_later_events() {
    let root = tempfile::tempdir().unwrap();
    let store = VmLogs::new(root.path().to_owned());
    for n in 1..=3 {
        store
            .append(
                &vm(n),
                record(0, VmLogLevel::Info, VmLogSource::Lifecycle, "x"),
            )
            .unwrap();
    }
    store.purge(&vm(1)).unwrap();
    store
        .append(
            &vm(1),
            record(1, VmLogLevel::Info, VmLogSource::Api, "late"),
        )
        .unwrap();
    assert!(!root.path().join(vm(1).as_str()).exists());
    assert!(messages(&store, &vm(1), VmLogQuery::default()).is_empty());
    std::fs::create_dir(root.path().join("not-a-vm")).unwrap();
    let known = vm(2);
    assert_eq!(store.retain(|id| *id == known).unwrap(), 1);
    assert!(root.path().join(vm(2).as_str()).exists());
    assert!(!root.path().join(vm(3).as_str()).exists());
    assert!(root.path().join("not-a-vm").exists());
}

#[test]
fn a_vm_with_no_log_reads_as_empty() {
    let root = tempfile::tempdir().unwrap();
    let store = VmLogs::new(root.path().join("missing"));
    let page = store.query(&vm(7), &filter(VmLogQuery::default())).unwrap();
    assert!(page.records.is_empty() && page.next.is_none() && page.bytes == 0);
}
