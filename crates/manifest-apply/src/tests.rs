use crate::{apply, preflight};
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, FileAssetUpload, KernelAlias, ManifestDocument, UpstreamProxyInput,
};
use serde_json::{Value, json};

/// Two administrators, a catalog kernel, and for `owner` the asset and secret the document
/// references.
async fn fixture() -> (tempfile::TempDir, Runtime, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut owners = Vec::new();
    for name in ["owner", "other"] {
        owners.push(
            firemage_queries::add_user(&db, name.into(), None, true, None)
                .await
                .unwrap()
                .id,
        );
    }
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            asset_dir: Some(dir.path().join("files")),
            kernel_dir: Some(dir.path().join("kernels")),
            ..Default::default()
        },
    );
    std::fs::create_dir_all(runtime.config.kernel_dir()).unwrap();
    std::fs::write(runtime.config.kernel_dir().join("vmlinux-test"), b"kernel").unwrap();
    let owner = owners.remove(0);
    runtime
        .upload_file_asset(
            &owner,
            FileAssetUpload {
                alias: "source".into(),
                filename: "source.tar.gz".into(),
            },
            b"archive".to_vec(),
        )
        .await
        .unwrap();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "token", "value")
        .await
        .unwrap();
    (dir, runtime, owner, owners.remove(0))
}
fn value() -> Value {
    json!({
        "version": 1,
        "kernels": [{"name": "vmlinux-test", "alias": "linux"}],
        "assets": [{"alias": "source"}],
        "secrets": ["token"],
        "networks": [{
            "name": "ci", "subnet": "10.77.1.0/29", "gateway": "10.77.1.1",
            "policy": {"mode": "firemage-only"}
        }],
        "upstream_proxies": [{"alias": "corp", "proxy": {"url": "http://proxy.internal:3128"}}],
        "egress": [{"alias": "github", "upstream_proxy": "corp", "policy": {}}],
        "vms": [{
            "outputs": [{"path": "firemage/output/result"}],
            "config": {
                "version": 1, "kernel_alias": "linux", "egress_policy_alias": "github",
                "attachments": [{"alias": "source", "destination": "/opt/source.tar.gz"}],
                "vm": {
                    "name": "build", "kind": "job",
                    "environment": {"TOKEN": {"secret": "token"}},
                    "network": {"network": "ci", "address": "10.77.1.2", "mac": "02:00:00:00:00:02"}
                }
            }
        }]
    })
}
fn document(edit: impl FnOnce(&mut Value)) -> ManifestDocument {
    let mut value = value();
    edit(&mut value);
    // Edited kernel and asset aliases are the ones the VM references, so it stays valid.
    let (kernel, asset) = (
        value["kernels"][0]["alias"].clone(),
        value["assets"][0]["alias"].clone(),
    );
    if let Some(vm) = value["vms"].get_mut(0) {
        vm["config"]["kernel_alias"] = kernel;
        vm["config"]["attachments"][0]["alias"] = asset;
    }
    let document: ManifestDocument = serde_json::from_value(value).unwrap();
    document.validate(false).unwrap();
    document
}
fn actions(entries: &[firemage_wire::AppliedResource]) -> Vec<AppliedAction> {
    entries.iter().map(|entry| entry.action).collect()
}
type Edit = fn(&mut Value);
fn proxy(alias: &str) -> UpstreamProxyInput {
    serde_json::from_value(json!({"alias": alias, "proxy": {"url": "http://proxy.internal:3128"}}))
        .unwrap()
}

#[tokio::test]
async fn preflight_reports_missing_references_as_not_found() {
    let (_dir, runtime, owner, _) = fixture().await;
    preflight(&runtime, &owner, &document(|_| {}))
        .await
        .unwrap();
    let edits: [(&str, Edit); 4] = [
        ("secret \"nope\"", |v| {
            v["secrets"] = json!(["token", "nope"])
        }),
        ("asset \"nope\"", |v| {
            v["assets"][0]["alias"] = "nope".into()
        }),
        ("kernel \"nope\"", |v| {
            v["kernels"][0] = json!({"name": "nope", "alias": "linux"})
        }),
        ("upstream proxy \"nope\"", |v| {
            v["egress"][0]["upstream_proxy"] = "nope".into()
        }),
    ];
    for (expected, edit) in edits {
        let error = preflight(&runtime, &owner, &document(edit))
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert!(error.is::<firemage_queries::NotFound>(), "{error}");
    }
}

#[tokio::test]
async fn preflight_refuses_a_kernel_alias_held_by_another_kernel() {
    let (_dir, runtime, owner, _) = fixture().await;
    runtime
        .alias_kernel(
            "vmlinux-test",
            &KernelAlias {
                alias: Some("taken".into()),
            },
        )
        .await
        .unwrap();
    let held = preflight(
        &runtime,
        &owner,
        &document(|v| {
            v["kernels"][0] = json!({
                "name": "vmlinux-other", "alias": "taken",
                "url": "https://kernels.example/x", "sha256": "0".repeat(64)
            })
        }),
    )
    .await
    .unwrap_err();
    assert!(
        held.to_string().contains("held by kernel vmlinux-test"),
        "{held}"
    );
}

#[tokio::test]
async fn preflight_refuses_an_ambiguous_vm_name() {
    let (_dir, runtime, owner, _) = fixture().await;
    for _ in 0..2 {
        runtime
            .define(
                &owner,
                serde_json::from_value(json!({"name": "build"})).unwrap(),
            )
            .await
            .unwrap();
    }
    let ambiguous = preflight(&runtime, &owner, &document(|_| {}))
        .await
        .unwrap_err();
    assert!(ambiguous.to_string().contains("ambiguous"), "{ambiguous}");
}

#[tokio::test]
async fn preflight_refuses_a_network_name_held_by_another_account() {
    let (_dir, runtime, owner, other) = fixture().await;
    firemage_queries::insert_network(
        &runtime.db,
        &other,
        "ci",
        json!({"name": "ci", "subnet": "10.9.0.0/29", "gateway": "10.9.0.1"}).to_string(),
    )
    .await
    .unwrap();
    let foreign = preflight(&runtime, &owner, &document(|_| {}))
        .await
        .unwrap_err();
    assert!(foreign.to_string().contains("another account"), "{foreign}");
}

#[tokio::test]
async fn an_unknown_start_name_fails_in_the_start_section_after_the_vms_landed() {
    let (_dir, runtime, owner, _) = fixture().await;
    let error = apply(&runtime, &owner, &document(|_| {}), &["nope".into()])
        .await
        .unwrap_err();
    let failed = error.failed.as_ref().unwrap();
    assert_eq!(
        (failed.section.as_str(), failed.key.as_str()),
        ("start", "nope")
    );
    assert!(error.to_string().contains("unknown VM"), "{error}");
    assert_eq!(error.applied.vms.len(), 1);
}

#[tokio::test]
async fn applying_twice_converges_and_keeps_vm_identity_and_runs() {
    let (_dir, runtime, owner, _) = fixture().await;
    let doc = document(|_| {});
    preflight(&runtime, &owner, &doc).await.unwrap();
    let first = apply(&runtime, &owner, &doc, &[]).await.unwrap();
    // The catalog kernel carried an automatic alias, so the first pass aligns it.
    assert_eq!(actions(&first.kernels), [AppliedAction::Updated]);
    assert_eq!(actions(&first.assets), [AppliedAction::Unchanged]);
    for section in [
        &first.networks,
        &first.upstream_proxies,
        &first.egress,
        &first.vms,
    ] {
        assert_eq!(actions(section), [AppliedAction::Created]);
    }
    let kernels = runtime.kernels().await.unwrap();
    assert_eq!(kernels[0].alias.as_deref(), Some("linux"));
    let vm_id = first.vms[0].id.clone().unwrap();
    let policy =
        firemage_queries::egress_policy(&runtime.db, &owner, first.egress[0].id.as_ref().unwrap())
            .await
            .unwrap();
    assert_eq!(policy.upstream_proxy_id, first.upstream_proxies[0].id);
    firemage_queries::insert_run(&runtime.db, &owner, &vm_id, None)
        .await
        .unwrap();
    preflight(&runtime, &owner, &doc).await.unwrap();
    let second = apply(&runtime, &owner, &doc, &[]).await.unwrap();
    for section in [
        &second.kernels,
        &second.assets,
        &second.networks,
        &second.upstream_proxies,
        &second.egress,
    ] {
        assert_eq!(actions(section), [AppliedAction::Unchanged]);
    }
    assert_eq!(actions(&second.vms), [AppliedAction::Updated]);
    assert_eq!(second.vms[0].id.as_deref(), Some(vm_id.as_str()));
    assert_eq!(second.networks[0].id, first.networks[0].id);
    assert_eq!(second.egress[0].id, first.egress[0].id);
    assert_eq!(runtime.runs(&owner, &vm_id).await.unwrap().runs.len(), 1);
    let vm = firemage_runtime::view(
        firemage_queries::vm(&runtime.db, &owner, &vm_id)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        vm.spec.network.as_ref().unwrap().address.to_string(),
        "10.77.1.2"
    );
    assert_eq!(vm.spec.attachments.len(), 1);
    assert_eq!(vm.spec.egress_policy, first.egress[0].id);
}

#[tokio::test]
async fn references_resolve_in_the_callers_library_only() {
    let (_dir, runtime, owner, other) = fixture().await;
    runtime
        .upload_file_asset(
            &other,
            FileAssetUpload {
                alias: "private".into(),
                filename: "private.bin".into(),
            },
            b"secret".to_vec(),
        )
        .await
        .unwrap();
    runtime
        .create_upstream_proxy(&other, proxy("theirs"))
        .await
        .unwrap();
    let mine = runtime
        .create_upstream_proxy(&owner, proxy("mine"))
        .await
        .unwrap();
    let error = preflight(
        &runtime,
        &owner,
        &document(|v| v["assets"][0]["alias"] = "private".into()),
    )
    .await
    .unwrap_err();
    assert!(error.is::<firemage_queries::NotFound>(), "{error}");
    let catalog_only = |alias: &str| {
        let alias = alias.to_owned();
        document(move |v| {
            v["upstream_proxies"] = json!([]);
            v["egress"][0]["upstream_proxy"] = alias.into();
        })
    };
    let error = preflight(&runtime, &owner, &catalog_only("theirs"))
        .await
        .unwrap_err();
    assert!(error.is::<firemage_queries::NotFound>(), "{error}");
    let doc = catalog_only("mine");
    preflight(&runtime, &owner, &doc).await.unwrap();
    let applied = apply(&runtime, &owner, &doc, &[]).await.unwrap();
    assert!(applied.upstream_proxies.is_empty());
    let policy = firemage_queries::egress_policy(
        &runtime.db,
        &owner,
        applied.egress[0].id.as_ref().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(policy.upstream_proxy_id.as_deref(), Some(mine.id.as_str()));
}

#[tokio::test]
async fn a_failure_reports_the_section_and_what_landed_before_it() {
    let (_dir, runtime, owner, _) = fixture().await;
    apply(&runtime, &owner, &document(|_| {}), &[])
        .await
        .unwrap();
    // A referenced network cannot change definition, so the second apply stops there.
    let changed = document(|v| v["networks"][0]["gateway"] = "10.77.1.3".into());
    preflight(&runtime, &owner, &changed).await.unwrap();
    let error = apply(&runtime, &owner, &changed, &[]).await.unwrap_err();
    let failed = error.failed.as_ref().unwrap();
    assert_eq!(
        (failed.section.as_str(), failed.key.as_str()),
        ("networks", "ci")
    );
    assert!(error.to_string().contains("referenced"), "{error}");
    assert_eq!(error.applied.kernels.len(), 1);
    assert_eq!(error.applied.assets.len(), 1);
    assert!(error.applied.networks.is_empty() && error.applied.vms.is_empty());
}
