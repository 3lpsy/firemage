use firemage_manifest_apply::{apply, preflight};
use firemage_runtime::{Runtime, vmm_fixture};
use firemage_wire::{
    AppliedAction, AppliedResource, ManifestApplied, ManifestDocument, VmAction, VmSpec,
};
use serde_json::{Value, json};
use tokio::process::Child;

/// One administrator whose trusted VMs a stand-in VMM can hold running, paused or ready.
struct Fixture {
    _dir: tempfile::TempDir,
    runtime: Runtime,
    owner: String,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            kernel_dir: Some(dir.path().join("kernels")),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    std::fs::create_dir_all(runtime.config.kernel_dir()).unwrap();
    std::fs::write(runtime.config.kernel_dir().join("vmlinux-test"), b"kernel").unwrap();
    Fixture {
        _dir: dir,
        runtime,
        owner,
    }
}

// No network, so refreshing a stand-in VM needs no host routing.
fn vm(name: &str) -> Value {
    json!({"config": {"version": 1, "kernel_alias": "linux", "vm": {
        "name": name, "kind": "persistent", "security": {"mode": "trusted"},
        "guest_agent": true, "web_terminal": {"command": ["/bin/sh"]}
    }}})
}

fn document(edit: impl FnOnce(&mut Value)) -> ManifestDocument {
    let mut value = json!({
        "version": 1, "kernels": [{"name": "vmlinux-test", "alias": "linux"}], "vms": [vm("agent")]
    });
    edit(&mut value);
    let document: ManifestDocument = serde_json::from_value(value).unwrap();
    document.validate(false).unwrap();
    document
}

fn entry<'a>(applied: &'a ManifestApplied, key: &str) -> &'a AppliedResource {
    applied.vms.iter().find(|entry| entry.key == key).unwrap()
}

impl Fixture {
    async fn apply(&self, document: &ManifestDocument) -> ManifestApplied {
        preflight(&self.runtime, &self.owner, document)
            .await
            .unwrap();
        apply(&self.runtime, &self.owner, document, &[], false)
            .await
            .unwrap()
    }
    /// The stored state and spec text.
    async fn stored(&self, id: &str) -> (String, String) {
        let row = firemage_queries::vm(&self.runtime.db, &self.owner, id)
            .await
            .unwrap();
        (row.state, row.spec)
    }
    async fn state(&self, id: &str) -> String {
        self.stored(id).await.0
    }
    async fn spec(&self, id: &str) -> VmSpec {
        serde_json::from_str(&self.stored(id).await.1).unwrap()
    }
    /// Ends the stand-in VMM so Refresh records the VM stopped and it can attach again.
    async fn stop(&self, id: &str, mut child: Child) {
        child.kill().await.unwrap();
        self.runtime
            .action(&self.owner, id, VmAction::Refresh)
            .await
            .unwrap();
        assert_eq!(self.state(id).await, "stopped");
    }
}

#[tokio::test]
async fn unchanged_running_and_paused_vms_report_unchanged() {
    let fixture = fixture().await;
    let doc = document(|_| {});
    let id = fixture.apply(&doc).await.vms[0].id.clone().unwrap();
    for (state, recorded) in [("Running", "running"), ("Paused", "paused")] {
        let child = vmm_fixture::attach(&fixture.runtime, &fixture.owner, &id, state).await;
        let agent = fixture.apply(&doc).await.vms.remove(0);
        assert_eq!(agent.action, AppliedAction::Unchanged, "{state}");
        assert!(
            agent.fields.is_empty() && agent.reason.is_none(),
            "{agent:?}"
        );
        assert_eq!(fixture.state(&id).await, recorded);
        fixture.stop(&id, child).await;
    }
}

#[tokio::test]
async fn a_live_field_applies_to_a_running_vm() {
    let fixture = fixture().await;
    let id = fixture.apply(&document(|_| {})).await.vms[0]
        .id
        .clone()
        .unwrap();
    let child = vmm_fixture::attach(&fixture.runtime, &fixture.owner, &id, "Running").await;
    let changed = document(|value| {
        value["vms"][0]["config"]["vm"]["web_terminal"]["command"] = json!(["/bin/bash"]);
    });
    let agent = fixture.apply(&changed).await.vms.remove(0);
    assert_eq!(agent.action, AppliedAction::Updated);
    assert_eq!(agent.fields, ["web_terminal.command"]);
    assert!(agent.live);
    let terminal = fixture.spec(&id).await.web_terminal.unwrap();
    assert_eq!(terminal.command, ["/bin/bash"]);
    assert_eq!(fixture.state(&id).await, "running");
    fixture.stop(&id, child).await;
}

#[tokio::test]
async fn a_guest_service_change_on_a_paused_or_ready_vm_is_pending() {
    let fixture = fixture().await;
    let id = fixture.apply(&document(|_| {})).await.vms[0]
        .id
        .clone()
        .unwrap();
    let without = document(|value| {
        value["vms"][0]["config"]["vm"]
            .as_object_mut()
            .unwrap()
            .remove("web_terminal");
    });
    for (state, reason) in [
        ("Paused", "web_terminal: Resume the VM to apply this change"),
        (
            "Not started",
            "web_terminal: Start the VM before updating its guest services",
        ),
    ] {
        let child = vmm_fixture::attach(&fixture.runtime, &fixture.owner, &id, state).await;
        let agent = fixture.apply(&without).await.vms.remove(0);
        assert_eq!(agent.action, AppliedAction::Pending, "{state}");
        assert_eq!(agent.fields, ["web_terminal"], "{state}");
        assert_eq!(agent.reason.as_deref(), Some(reason));
        assert!(fixture.spec(&id).await.web_terminal.is_some(), "{state}");
        fixture.stop(&id, child).await;
    }
}

#[tokio::test]
async fn a_restart_only_change_is_pending_and_the_rest_applies() {
    let fixture = fixture().await;
    let both = |memory: Option<u32>| {
        document(move |value| {
            value["vms"].as_array_mut().unwrap().push(vm("spare"));
            for vm in value["vms"].as_array_mut().unwrap() {
                if let Some(memory) = memory {
                    vm["config"]["vm"]["memory_mib"] = memory.into();
                }
            }
        })
    };
    let first = fixture.apply(&both(None)).await;
    let (agent_id, spare_id) = (
        entry(&first, "agent").id.clone().unwrap(),
        entry(&first, "spare").id.clone().unwrap(),
    );
    let before = fixture.spec(&agent_id).await;
    assert_ne!(before.memory_mib, 512);
    let child = vmm_fixture::attach(&fixture.runtime, &fixture.owner, &agent_id, "Running").await;
    let applied = fixture.apply(&both(Some(512))).await;
    let agent = entry(&applied, "agent");
    assert_eq!(agent.action, AppliedAction::Pending);
    assert_eq!(agent.fields, ["memory_mib"]);
    assert_eq!(
        agent.reason.as_deref(),
        Some("Requires restart: memory_mib. Stop the VM before saving these fields.")
    );
    assert_eq!(
        fixture.stored(&agent_id).await.1,
        serde_json::to_string(&before).unwrap()
    );
    let spare = entry(&applied, "spare");
    assert_eq!(
        (spare.action, spare.fields.as_slice(), spare.live),
        (
            AppliedAction::Updated,
            ["memory_mib".to_string()].as_slice(),
            false
        )
    );
    assert_eq!(fixture.spec(&spare_id).await.memory_mib, 512);
    fixture.stop(&agent_id, child).await;
}

#[tokio::test]
async fn a_pending_vm_is_not_started() {
    let fixture = fixture().await;
    let id = fixture.apply(&document(|_| {})).await.vms[0]
        .id
        .clone()
        .unwrap();
    let child = vmm_fixture::attach(&fixture.runtime, &fixture.owner, &id, "Not started").await;
    let changed = document(|value| value["vms"][0]["config"]["vm"]["memory_mib"] = 512.into());
    preflight(&fixture.runtime, &fixture.owner, &changed)
        .await
        .unwrap();
    let error = apply(
        &fixture.runtime,
        &fixture.owner,
        &changed,
        &["agent".into()],
        false,
    )
    .await
    .unwrap_err();
    let failed = error.failed.as_ref().unwrap();
    assert_eq!(
        (failed.section.as_str(), failed.key.as_str()),
        ("start", "agent")
    );
    assert!(
        error
            .to_string()
            .contains("waiting for a restart (memory_mib)"),
        "{error}"
    );
    assert_eq!(error.applied.vms[0].action, AppliedAction::Pending);
    assert_eq!(fixture.state(&id).await, "ready");
    fixture.stop(&id, child).await;
}
