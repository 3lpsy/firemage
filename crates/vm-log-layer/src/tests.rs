use crate::{VmLogLayer, VmLogSink, VmScopeFilter, source_for_target, vm_span};
use firemage_wire_vm_log::{VmId, VmLogLevel, VmLogRecord, VmLogSource};
use std::sync::{Arc, Mutex};
use tracing_subscriber::{Layer, layer::SubscriberExt};

const VM_A: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
const VM_B: &str = "0a1b2c3d-0000-4000-8000-00000000000b";

#[derive(Default)]
struct Memory(Mutex<Vec<(VmId, VmLogRecord)>>);

impl VmLogSink for Memory {
    fn append(&self, vm: &VmId, record: VmLogRecord) -> std::io::Result<()> {
        tracing::info!(vm = %vm, "a sink that logs must not recurse");
        self.0.lock().unwrap().push((vm.clone(), record));
        Ok(())
    }
}

fn routed(run: impl FnOnce()) -> Vec<(VmId, VmLogRecord)> {
    let memory = Arc::new(Memory::default());
    let subscriber = tracing_subscriber::registry()
        .with(VmLogLayer::with_sink(memory.clone()).with_filter(VmScopeFilter));
    tracing::subscriber::with_default(subscriber, run);
    std::mem::take(&mut *memory.0.lock().unwrap())
}

#[test]
fn events_route_by_their_own_or_an_enclosing_vm_field() {
    let records = routed(|| {
        tracing::info!("no vm, not routed");
        tracing::warn!(vm = VM_A, attempt = 2, "direct field");
        tracing::info!(vm = "../not-a-vm", "invalid id, not routed");
        let span = vm_span!(VM_B, Mount, mount = "cache");
        let _entered = span.enter();
        tracing::debug!(bytes = 7u64, "inherited from the span");
        tracing::trace!("trace is never stored");
        let inner = tracing::debug_span!("inner", step = "attach");
        let _inner = inner.enter();
        tracing::error!(log_source = "disk", "event source wins");
    });
    let summary: Vec<_> = records
        .iter()
        .map(|(vm, record)| {
            (
                vm.as_str(),
                record.level,
                record.source,
                record.message.as_str(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                VM_A,
                VmLogLevel::Warn,
                VmLogSource::Lifecycle,
                "direct field"
            ),
            (
                VM_B,
                VmLogLevel::Debug,
                VmLogSource::Mount,
                "inherited from the span"
            ),
            (
                VM_B,
                VmLogLevel::Error,
                VmLogSource::Disk,
                "event source wins"
            ),
        ]
    );
    assert_eq!(records[0].1.fields["attempt"], "2");
    let last = &records[2].1.fields;
    assert_eq!(
        (last["mount"].as_str(), last["step"].as_str()),
        ("cache", "attach")
    );
    assert!(!last.contains_key("vm") && !last.contains_key("log_source"));
}

#[test]
fn a_vm_recorded_later_on_a_span_routes_what_follows() {
    let records = routed(|| {
        let span = tracing::info_span!("http", route = "/v1/vms/{id}", vm = tracing::field::Empty);
        let _entered = span.enter();
        tracing::info!("before authorization");
        span.record("vm", VM_A);
        tracing::info!(log_source = "api", "after authorization");
        tracing::debug!(vm_log = false, "opted out");
    });
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].1.source, VmLogSource::Api);
    assert_eq!(records[0].1.fields["route"], "/v1/vms/{id}");
}

#[test]
fn a_vm_list_copies_the_event_into_each_log() {
    let records = routed(|| {
        let shared = format!("{VM_B}, {VM_A},{VM_A}");
        tracing::warn!(vm = %shared, log_source = "mount", "shared mount unhealthy");
        let span = vm_span!(format!("{VM_A},bogus"), Service);
        let _entered = span.enter();
        tracing::info!("one valid id in the list");
    });
    let summary: Vec<_> = records
        .iter()
        .map(|(vm, record)| (vm.as_str(), record.source, record.message.as_str()))
        .collect();
    assert_eq!(
        summary,
        vec![
            (VM_A, VmLogSource::Mount, "shared mount unhealthy"),
            (VM_B, VmLogSource::Mount, "shared mount unhealthy"),
            (VM_A, VmLogSource::Service, "one valid id in the list"),
        ]
    );
}

#[test]
fn credentials_are_scrubbed_before_the_sink() {
    let records = routed(|| {
        tracing::warn!(
            vm = VM_A,
            url = "https://user:hunter2-secret@example.test/x?token=abc",
            "pull failed with Bearer abcdefghijklmnopqrstuvwxyz"
        );
    });
    let record = &records[0].1;
    assert!(!record.message.contains("abcdefghijklmnopqrstuvwxyz"));
    assert!(!record.fields["url"].contains("hunter2-secret"));
    assert!(!record.fields["url"].contains("abc"));
}

#[test]
fn credential_named_fields_are_masked_whole() {
    let records = routed(|| {
        tracing::warn!(
            vm = VM_A,
            token = "plain-value",
            api_key = "k1",
            token_id = "t-7",
            session_id = "s-1",
            "credential fields"
        );
    });
    let fields = &records[0].1.fields;
    assert_eq!(fields["token"], firemage_redact::MASK);
    assert_eq!(fields["api_key"], firemage_redact::MASK);
    assert_eq!(fields["token_id"], "t-7");
    assert_eq!(fields["session_id"], "s-1");
}

#[test]
fn module_paths_imply_a_source() {
    assert_eq!(
        source_for_target("firemage_runtime::mounts::live"),
        Some(VmLogSource::Mount)
    );
    assert_eq!(
        source_for_target("firemage_server::request_log"),
        Some(VmLogSource::Api)
    );
    assert_eq!(
        source_for_target("firemage_runtime::rootfs::grow"),
        Some(VmLogSource::Disk)
    );
    assert_eq!(source_for_target("firemage_runtime::lifecycle"), None);
}

#[test]
fn an_explicit_parent_routes_an_event_outside_its_span() {
    let records = routed(|| {
        let span = vm_span!(VM_A, Boot);
        tracing::info!(parent: &span, "vm action requested");
        tracing::info!("not tied to a VM");
    });
    let messages: Vec<_> = records.iter().map(|(_, r)| r.message.as_str()).collect();
    assert_eq!(messages, vec!["vm action requested"]);
    assert_eq!(records[0].1.source, VmLogSource::Boot);
}
