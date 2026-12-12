use crate::{apply, preflight, preflight_pending};
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, FileAssetUpload, KernelAlias, ManifestDocument, ManifestPending,
    UpstreamProxyInput,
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
        .assets()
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
        "egress": [{"alias": "github", "policy": {"http": {"rules": [{"host": "api.example.com", "connection": {"route": {"mode": "proxy", "proxy": "corp"}, "dns": "server"}}]}}}],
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
            v["egress"][0]["policy"]["http"]["rules"][0]["connection"]["route"]["proxy"] =
                "nope".into()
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
async fn preflight_counts_pending_uploads_as_present_and_checks_the_rest() {
    let (_dir, runtime, owner, _) = fixture().await;
    let pending = ManifestPending {
        secrets: ["fresh".to_string()].into(),
        assets: ["upload".to_string()].into(),
        kernels: ["vmlinux-upload".to_string()].into(),
    };
    let fresh = document(|v| {
        v["secrets"] = json!(["token", "fresh"]);
        v["assets"][0]["alias"] = "upload".into();
        v["kernels"][0] = json!({"name": "vmlinux-upload", "alias": "linux"});
    });
    preflight_pending(&runtime, &owner, &fresh, &pending)
        .await
        .unwrap();
    let error = preflight(&runtime, &owner, &fresh).await.unwrap_err();
    assert!(error.is::<firemage_queries::NotFound>(), "{error}");
    let typo = document(|v| {
        v["secrets"] = json!(["token", "fresh"]);
        v["egress"][0]["policy"]["http"]["rules"][0]["connection"]["route"]["proxy"] =
            "nope".into();
    });
    let error = preflight_pending(&runtime, &owner, &typo, &pending)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("upstream proxy \"nope\""),
        "{error}"
    );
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
    let error = apply(&runtime, &owner, &document(|_| {}), &["nope".into()], false)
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
    let first = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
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
    let definition: firemage_wire::EgressPolicy = serde_json::from_str(&policy.spec).unwrap();
    assert_eq!(
        definition
            .proxy_references()
            .into_iter()
            .collect::<Vec<_>>(),
        [first.upstream_proxies[0].id.as_deref().unwrap()]
    );
    firemage_queries::insert_run(&runtime.db, &owner, &vm_id, None)
        .await
        .unwrap();
    // An unchanged reapply writes nothing, so a failed VM keeps its state and error.
    let row = firemage_queries::vm(&runtime.db, &owner, &vm_id)
        .await
        .unwrap();
    firemage_queries::set_vm_state(&runtime.db, row, "failed", Some("boot failed".into()), None)
        .await
        .unwrap();
    preflight(&runtime, &owner, &doc).await.unwrap();
    let second = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    for section in [
        &second.kernels,
        &second.assets,
        &second.networks,
        &second.upstream_proxies,
        &second.egress,
    ] {
        assert_eq!(actions(section), [AppliedAction::Unchanged]);
    }
    assert_eq!(actions(&second.vms), [AppliedAction::Unchanged]);
    assert!(second.vms[0].fields.is_empty());
    assert_eq!(second.vms[0].id.as_deref(), Some(vm_id.as_str()));
    let row = firemage_queries::vm(&runtime.db, &owner, &vm_id)
        .await
        .unwrap();
    // Refresh may append that this routing-less fixture could not tear the network down.
    assert_eq!(row.state, "failed");
    assert!(row.error.unwrap().starts_with("boot failed"));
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
        vm.spec.network.as_ref().unwrap().address,
        Some("10.77.1.2".parse().unwrap())
    );
    assert_eq!(vm.spec.attachments.len(), 1);
    assert_eq!(vm.spec.egress_policies.first(), first.egress[0].id.as_ref());
}

#[tokio::test]
async fn inline_egress_reapplies_unchanged_and_imports_only_a_changed_policy() {
    let (_dir, runtime, owner, _) = fixture().await;
    let inline = |host: &'static str| {
        document(move |v| {
            let config = &mut v["vms"][0]["config"];
            config
                .as_object_mut()
                .unwrap()
                .remove("egress_policy_alias");
            config["vm"]["egress"] = json!({"http": {"rules": [
                {"host": host, "connection": {"route": {"mode": "direct"}}}
            ]}});
        })
    };
    let imported = || async {
        firemage_queries::egress_policies(&runtime.db, Some(&owner))
            .await
            .unwrap()
            .into_iter()
            .filter(|row| row.alias.starts_with("vm-"))
            .count()
    };
    for (host, action, count) in [
        ("api.example.com", AppliedAction::Created, 1),
        ("api.example.com", AppliedAction::Unchanged, 1),
        ("other.example.com", AppliedAction::Updated, 2),
    ] {
        let doc = inline(host);
        preflight(&runtime, &owner, &doc).await.unwrap();
        let applied = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
        assert_eq!(actions(&applied.vms), [action], "{host}");
        if action == AppliedAction::Updated {
            assert_eq!(applied.vms[0].fields, ["egress_policies"]);
        }
        assert_eq!(imported().await, count, "{host}");
    }
}

#[tokio::test]
async fn omitted_address_and_mac_are_assigned_once_and_kept_on_reapply() {
    let (_dir, runtime, owner, _) = fixture().await;
    let doc = document(|v| v["vms"][0]["config"]["vm"]["network"] = json!({"network": "ci"}));
    let mut attachments = Vec::new();
    for _ in 0..2 {
        let applied = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
        let id = applied.vms[0].id.clone().unwrap();
        let row = firemage_queries::vm(&runtime.db, &owner, &id)
            .await
            .unwrap();
        let vm = firemage_runtime::view(row).unwrap();
        attachments.push(serde_json::to_value(vm.spec.network.unwrap()).unwrap());
    }
    assert_eq!(attachments[0]["address"], "10.77.1.2");
    assert!(attachments[0]["mac"].as_str().unwrap().starts_with("02:"));
    assert_eq!(attachments[0], attachments[1]);
}

#[tokio::test]
async fn references_resolve_in_the_callers_library_only() {
    let (_dir, runtime, owner, other) = fixture().await;
    runtime
        .assets()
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
            v["egress"][0]["policy"]["http"]["rules"][0]["connection"]["route"]["proxy"] =
                alias.into();
        })
    };
    let error = preflight(&runtime, &owner, &catalog_only("theirs"))
        .await
        .unwrap_err();
    assert!(error.is::<firemage_queries::NotFound>(), "{error}");
    let doc = catalog_only("mine");
    preflight(&runtime, &owner, &doc).await.unwrap();
    let applied = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    assert!(applied.upstream_proxies.is_empty());
    let policy = firemage_queries::egress_policy(
        &runtime.db,
        &owner,
        applied.egress[0].id.as_ref().unwrap(),
    )
    .await
    .unwrap();
    let definition: firemage_wire::EgressPolicy = serde_json::from_str(&policy.spec).unwrap();
    assert_eq!(
        definition
            .proxy_references()
            .into_iter()
            .collect::<Vec<_>>(),
        [mine.id.as_str()]
    );
}

/// Objects named before the 0.23 alias rule keep applying in place; every new name that
/// breaks it is listed by preflight.
#[tokio::test]
async fn legacy_names_apply_in_place_and_new_ones_are_listed() {
    let (_dir, runtime, owner, _) = fixture().await;
    let spec = json!({"name": "ci_net", "subnet": "10.77.1.0/29", "gateway": "10.77.1.1",
        "policy": {"mode": "firemage-only"}});
    firemage_queries::insert_network(&runtime.db, &owner, "ci_net", spec.to_string())
        .await
        .unwrap();
    let legacy = document(|v| {
        v["networks"][0]["name"] = "ci_net".into();
        v["vms"][0]["config"]["vm"]["network"]["network"] = "ci_net".into();
    });
    preflight(&runtime, &owner, &legacy).await.unwrap();
    let applied = apply(&runtime, &owner, &legacy, &[], false).await.unwrap();
    assert_eq!(actions(&applied.networks), [AppliedAction::Unchanged]);
    let fresh = document(|v| {
        v["upstream_proxies"][0]["alias"] = "corp proxy".into();
        v["egress"][0]["policy"]["http"]["rules"][0]["connection"]["route"]["proxy"] =
            "corp proxy".into();
        v["vms"][0]["config"]["vm"]["name"] = "build_2".into();
    });
    let error = preflight(&runtime, &owner, &fresh).await.unwrap_err();
    assert!(
        error
            .to_string()
            .ends_with(r#"rename upstream proxy "corp proxy", VM "build_2""#),
        "{error}"
    );
}

#[tokio::test]
async fn a_failure_reports_the_section_and_what_landed_before_it() {
    let (_dir, runtime, owner, _) = fixture().await;
    apply(&runtime, &owner, &document(|_| {}), &[], false)
        .await
        .unwrap();
    // A referenced network cannot change definition, so the second apply stops there.
    let changed = document(|v| v["networks"][0]["gateway"] = "10.77.1.3".into());
    preflight(&runtime, &owner, &changed).await.unwrap();
    let error = apply(&runtime, &owner, &changed, &[], false)
        .await
        .unwrap_err();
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

#[tokio::test]
async fn scp_git_assets_match_the_normalized_cached_source() {
    let (_dir, runtime, owner, _) = fixture().await;
    let stored = runtime
        .assets()
        .file_assets(&owner)
        .await
        .unwrap()
        .remove(0);
    let source: firemage_wire::RemoteResourceSource = serde_json::from_value(json!({
        "url": "ssh://git@127.0.0.1/~/team/repo.git",
        "connection": {"route": {"mode": "direct"}, "dns": "server"},
        "git": {"reference": {"kind": "branch", "name": "main"}},
        "auth": {"ssh": {"username": "git", "private_key_secret": "token", "host_key": {"mode": "tofu"}}},
        "resolved_commit": "a".repeat(40)
    })).unwrap();
    firemage_queries::set_resource_source(
        &runtime.db,
        firemage_wire::ResourceSourceKind::FileAsset,
        &stored.id,
        &owner,
        None,
        Some(&source),
    )
    .await
    .unwrap();
    let mut asset = serde_json::to_value(&source).unwrap();
    asset.as_object_mut().unwrap().remove("resolved_commit");
    asset["alias"] = "source".into();
    for url in [
        "git@127.0.0.1:team/repo.git",
        "ssh://git@127.0.0.1/~/team/repo.git",
    ] {
        asset["url"] = url.into();
        let document: ManifestDocument = serde_json::from_value(json!({
            "version": 1, "assets": [asset], "secrets": ["token"]
        }))
        .unwrap();
        document.validate(false).unwrap();
        preflight(&runtime, &owner, &document).await.unwrap();
        // The private address cannot be fetched; unchanged settings must use the cache.
        let applied = apply(&runtime, &owner, &document, &[], false)
            .await
            .unwrap();
        assert_eq!(actions(&applied.assets), [AppliedAction::Unchanged]);
        assert_eq!(applied.assets[0].id.as_deref(), Some(stored.id.as_str()));
    }
    let retained = firemage_queries::resource_source(
        &runtime.db,
        firemage_wire::ResourceSourceKind::FileAsset,
        &stored.id,
    )
    .await
    .unwrap()
    .unwrap();
    let retained: firemage_wire::RemoteResourceSource =
        serde_json::from_str(&retained.source).unwrap();
    assert_eq!(retained, source);
}

#[tokio::test]
async fn a_url_asset_converges_on_its_pin() {
    let (_dir, runtime, owner, _) = fixture().await;
    let stored = runtime
        .assets()
        .file_assets(&owner)
        .await
        .unwrap()
        .remove(0);
    firemage_queries::set_resource_source(
        &runtime.db,
        firemage_wire::ResourceSourceKind::FileAsset,
        &stored.id,
        &owner,
        None,
        Some(&firemage_wire::RemoteResourceSource {
            auth: Default::default(),
            git: None,
            resolved_commit: None,
            url: "https://127.0.0.1/source.tar.gz".into(),
            sha256: Some(stored.sha256.clone()),
            connection: firemage_wire::OutboundConnection {
                route: firemage_wire::OutboundRoute::Direct,
                dns: Some(firemage_wire::DestinationDns::Server),
            },
        }),
    )
    .await
    .unwrap();
    let pinned = |sha256: &str| {
        let sha256 = sha256.to_owned();
        document(move |v| {
            v["assets"][0] = json!({
                "alias": "source", "filename": "source.tar.gz",
                "url": "https://127.0.0.1/source.tar.gz", "sha256": sha256,
                "connection": {"route": {"mode": "direct"}, "dns": "server"},
            })
        })
    };
    // A pin matching the stored digest needs no download and reports unchanged.
    let doc = pinned(&stored.sha256);
    preflight(&runtime, &owner, &doc).await.unwrap();
    let applied = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    assert_eq!(actions(&applied.assets), [AppliedAction::Unchanged]);
    assert_eq!(applied.assets[0].id.as_deref(), Some(stored.id.as_str()));
    // A changed pin takes the replace path: the private test URL fails there, the bytes stay.
    let doc = pinned(&"0".repeat(64));
    preflight(&runtime, &owner, &doc).await.unwrap();
    let error = apply(&runtime, &owner, &doc, &[], false).await.unwrap_err();
    let failed = error.failed.as_ref().unwrap();
    assert_eq!(
        (failed.section.as_str(), failed.key.as_str()),
        ("assets", "source")
    );
    assert!(error.to_string().contains("public destination"), "{error}");
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &stored.id)
            .await
            .unwrap(),
        b"archive"
    );
    // Local replacement clears provenance, so a matching digest cannot skip a new source fetch.
    let replaced = runtime
        .assets()
        .replace_file_asset(
            &owner,
            &stored.id,
            Default::default(),
            b"archive-v2".to_vec(),
        )
        .await
        .unwrap();
    assert_ne!(replaced.sha256, stored.sha256);
    let error = apply(&runtime, &owner, &pinned(&replaced.sha256), &[], false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("public destination"), "{error}");
    assert!(
        firemage_queries::resource_source(
            &runtime.db,
            firemage_wire::ResourceSourceKind::FileAsset,
            &stored.id,
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &stored.id)
            .await
            .unwrap(),
        b"archive-v2"
    );
}

#[tokio::test]
async fn pinned_manifest_filename_change_requires_successful_replacement() {
    let (_dir, runtime, owner, _) = fixture().await;
    let stored = runtime
        .assets()
        .file_assets(&owner)
        .await
        .unwrap()
        .remove(0);
    let source = firemage_wire::RemoteResourceSource {
        auth: Default::default(),
        git: None,
        resolved_commit: None,
        url: "https://127.0.0.1/source.tar.gz".into(),
        sha256: Some(stored.sha256.clone()),
        connection: firemage_wire::OutboundConnection::direct(),
    };
    firemage_queries::set_resource_source(
        &runtime.db,
        firemage_wire::ResourceSourceKind::FileAsset,
        &stored.id,
        &owner,
        None,
        Some(&source),
    )
    .await
    .unwrap();
    let document: ManifestDocument = serde_json::from_value(json!({
        "version": 1,
        "assets": [{
            "alias": "source", "filename": "renamed.tar.gz",
            "url": source.url, "sha256": stored.sha256,
            "connection": source.connection
        }]
    }))
    .unwrap();
    document.validate(false).unwrap();
    preflight(&runtime, &owner, &document).await.unwrap();
    // A changed filename must exercise replacement even when the cached digest matches.
    let error = apply(&runtime, &owner, &document, &[], false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("public destination"), "{error}");
    let failed = error.failed.unwrap();
    assert_eq!(
        (failed.section.as_str(), failed.key.as_str()),
        ("assets", "source")
    );
    assert!(error.applied.assets.is_empty());
    let retained = runtime
        .assets()
        .file_asset(&owner, &stored.id)
        .await
        .unwrap();
    assert_eq!(retained.filename, stored.filename);
    assert_eq!(retained.sha256, stored.sha256);
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &stored.id)
            .await
            .unwrap(),
        b"archive"
    );
}

#[tokio::test]
async fn mounts_and_credential_providers_apply_idempotently_by_name() {
    let (_dir, mut runtime, owner, _) = fixture().await;
    runtime.config.mount_policy = Some(firemage_config::MountHostPolicy {
        allow_remote: true,
        worker_uid: Some(65534),
        worker_gid: Some(65534),
        ..Default::default()
    });
    let document: ManifestDocument = serde_json::from_value(json!({
        "version":1,
        "credential_providers":[{"name":"storage","source":{"kind":"stored-aws","access_key_secret":"token","secret_key_secret":"token"}}],
        "mounts":[{"name":"checkout","source":{"kind":"remote","endpoint_id":"workstation"}}]
    })).unwrap();
    let first = crate::apply_mount_catalog(&runtime, &owner, &document)
        .await
        .unwrap();
    assert_eq!(first.mounts[0].action, AppliedAction::Created);
    assert_eq!(first.credential_providers[0].action, AppliedAction::Created);
    let second = crate::apply_mount_catalog(&runtime, &owner, &document)
        .await
        .unwrap();
    assert_eq!(second.mounts[0].action, AppliedAction::Unchanged);
    assert_eq!(
        second.credential_providers[0].action,
        AppliedAction::Unchanged
    );
    assert_eq!(runtime.catalog_mounts(&owner).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_changed_mount_ignore_applies_while_its_vm_is_stopped() {
    let (_dir, mut runtime, owner, _) = fixture().await;
    runtime.config.mount_policy = Some(firemage_config::MountHostPolicy {
        allow_remote: true,
        worker_uid: Some(65534),
        worker_gid: Some(65534),
        ..Default::default()
    });
    let with_ignore = |ignore: Value| {
        document(move |value| {
            value["mounts"] = json!([{
                "name": "checkout", "source": {"kind": "remote", "endpoint_id": "workstation"},
                "ignore": ignore
            }]);
            value["vms"][0]["config"]["mounts"] =
                json!([{"name": "checkout", "guest_path": "/workspace"}]);
        })
    };
    let doc = with_ignore(json!([]));
    preflight(&runtime, &owner, &doc).await.unwrap();
    let first = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    let vm_id = first.vms[0].id.clone().unwrap();
    let doc = with_ignore(json!(["tmp"]));
    preflight(&runtime, &owner, &doc).await.unwrap();
    let second = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    assert_eq!(actions(&second.mounts), [AppliedAction::Updated]);
    assert_eq!(actions(&second.vms), [AppliedAction::Unchanged]);
    assert_eq!(second.vms[0].id.as_deref(), Some(vm_id.as_str()));
    let mounts = runtime.catalog_mounts(&owner).await.unwrap();
    assert_eq!(mounts[0].definition.ignore, ["tmp"]);
}

#[tokio::test]
async fn service_map_apply_keeps_route_ids_on_repeated_portable_import() {
    let (_dir, mut runtime, owner, _) = fixture().await;
    runtime.config.service_map_policy = Some(serde_json::from_value(json!({
        "enabled": true, "grants":[{"addresses":["127.0.0.1/32"],"ports":[{"first":2222,"last":2222}],"modes":["tcp"]}]
    })).unwrap());
    let value = json!({"version":1,"service_maps":[{
        "alias":"shell", "listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":2222}},
        "routes":[{"name":"ssh","guest_port":22}]
    }]});
    let first: ManifestDocument = serde_json::from_value(value.clone()).unwrap();
    first.validate(false).unwrap();
    preflight(&runtime, &owner, &first).await.unwrap();
    let created = apply(&runtime, &owner, &first, &[], false).await.unwrap();
    assert_eq!(created.service_maps[0].action, AppliedAction::Created);
    let original = runtime.service_maps(&owner).await.unwrap().remove(0);
    let second: ManifestDocument = serde_json::from_value(value).unwrap();
    assert_ne!(
        first.service_maps[0].routes[0].id,
        second.service_maps[0].routes[0].id
    );
    let unchanged = apply(&runtime, &owner, &second, &[], false).await.unwrap();
    assert_eq!(unchanged.service_maps[0].action, AppliedAction::Unchanged);
    let current = runtime.service_maps(&owner).await.unwrap().remove(0);
    assert_eq!(
        original.definition.routes[0].id,
        current.definition.routes[0].id
    );
    assert_eq!(original.revision, current.revision);
}

fn service_document() -> ManifestDocument {
    document(|value| {
        value["service_maps"] = json!([{
            "alias":"web", "listener":{"mode":"http","bind":{"address":"127.0.0.1","port":8080}},
            "routes":[{"name":"app","hostnames":["app.example.com"],"guest_port":80},
                      {"name":"spare","hostnames":["spare.example.com"],"guest_port":80}]
        }]);
        value["vms"][0]["config"]["services"] = json!([{"name":"web","route":"app"}]);
        let mut second = value["vms"][0].clone();
        second["config"]["vm"]["name"] = "second".into();
        second["config"]["vm"]["network"]["address"] = "10.77.1.3".into();
        second["config"]["vm"]["network"]["mac"] = "02:00:00:00:00:03".into();
        second["config"]["services"] = json!([]);
        value["vms"].as_array_mut().unwrap().push(second);
    })
}

#[tokio::test]
async fn service_manifest_moves_then_removes_bound_route_without_vm_order_dependency() {
    let (_dir, mut runtime, owner, _) = fixture().await;
    runtime.config.service_map_policy = Some(serde_json::from_value(json!({
        "enabled":true,"grants":[{"addresses":["127.0.0.1/32"],"ports":[{"first":8080,"last":8080}],"modes":["http"]}]
    })).unwrap());
    let mut doc = service_document();
    preflight(&runtime, &owner, &doc).await.unwrap();
    apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    let attachment = doc.vms[0].config.services.remove(0);
    doc.vms[1].config.services.push(attachment);
    doc.vms.swap(0, 1);
    preflight(&runtime, &owner, &doc).await.unwrap();
    let moved = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    assert_eq!(moved.vms.len(), 2);
    let map = runtime.service_maps(&owner).await.unwrap().remove(0);
    let second = firemage_queries::vms_by_name(&runtime.db, &owner, "second")
        .await
        .unwrap()
        .remove(0);
    assert_eq!(map.attachments[0].vm_id, second.id);
    doc.vms[0].config.services.clear();
    doc.service_maps[0]
        .routes
        .retain(|route| route.name == "spare");
    preflight(&runtime, &owner, &doc).await.unwrap();
    apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    let map = runtime.service_maps(&owner).await.unwrap().remove(0);
    assert!(map.attachments.is_empty());
    assert_eq!(map.definition.routes[0].name, "spare");
}

#[tokio::test]
async fn a_superseded_route_lands_with_its_vm_change_in_one_edit() {
    let superseded = || {
        let mut doc = service_document();
        doc.vms[0].config.services.clear();
        doc.vms[0].config.vm.memory_mib = 512;
        doc
    };
    for full in [false, true] {
        let (_dir, mut runtime, owner, _) = fixture().await;
        runtime.config.service_map_policy = Some(serde_json::from_value(json!({
            "enabled":true,"grants":[{"addresses":["127.0.0.1/32"],"ports":[{"first":8080,"last":8080}],"modes":["http"]}]
        })).unwrap());
        apply(&runtime, &owner, &service_document(), &[], false)
            .await
            .unwrap();
        let doc = superseded();
        let mut applied = firemage_wire::ManifestApplied::default();
        if full {
            applied = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
        } else {
            crate::service_bindings::prepare(
                &runtime,
                &owner,
                &doc,
                &mut applied,
                crate::vms::SERVER_IMPORT,
                crate::Mode::Apply,
            )
            .await
            .map_err(|failure| failure.source)
            .unwrap();
        }
        let build = applied
            .vms
            .iter()
            .find(|entry| entry.key == "build")
            .unwrap();
        assert_eq!(build.action, AppliedAction::Updated, "full={full}");
        assert_eq!(build.fields, ["memory_mib", "services"], "full={full}");
        assert_eq!(applied.vms.len(), if full { 2 } else { 1 });
        let row = firemage_queries::vms_by_name(&runtime.db, &owner, "build")
            .await
            .unwrap()
            .remove(0);
        let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec).unwrap();
        assert!(spec.services.is_empty());
        assert_eq!(spec.memory_mib, 512);
    }
}

#[tokio::test]
async fn direct_mode_drops_a_route_from_a_vm_with_a_local_disk() {
    let (dir, mut runtime, owner, _) = fixture().await;
    runtime.config.service_map_policy = Some(serde_json::from_value(json!({
        "enabled":true,"grants":[{"addresses":["127.0.0.1/32"],"ports":[{"first":8080,"last":8080}],"modes":["http"]}]
    })).unwrap());
    let mut doc = service_document();
    apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    let disk = dir.path().join("build.ext4");
    std::fs::write(&disk, b"disk").unwrap();
    runtime.config.local_asset_roots = Some(vec![dir.path().into()]);
    doc.vms[0].config.vm.rootfs = Some(firemage_wire::Asset::Local { path: disk });
    let direct = firemage_runtime::ImportOptions {
        allow_local: true,
        keep_address: true,
        rebuild: false,
    };
    let build = firemage_queries::vms_by_name(&runtime.db, &owner, "build")
        .await
        .unwrap()
        .remove(0);
    runtime
        .import_vm_document(
            &owner,
            doc.vms[0].config.clone(),
            None,
            Some(&build.id),
            direct,
        )
        .await
        .unwrap();
    doc.vms[0].config.services.clear();
    crate::apply_service_catalog(&runtime, &owner, &doc, crate::vms::SERVER_IMPORT)
        .await
        .unwrap_err();
    let applied = crate::apply_service_catalog(&runtime, &owner, &doc, direct)
        .await
        .unwrap();
    assert_eq!(applied.vms[0].fields, ["services"]);
    let map = runtime.service_maps(&owner).await.unwrap().remove(0);
    assert!(map.attachments.is_empty());
}

#[tokio::test]
async fn service_manifest_cannot_reassign_binding_from_vm_outside_document() {
    let (_dir, mut runtime, owner, _) = fixture().await;
    runtime.config.service_map_policy = Some(serde_json::from_value(json!({
        "enabled":true,"grants":[{"addresses":["127.0.0.1/32"],"ports":[{"first":8080,"last":8080}],"modes":["http"]}]
    })).unwrap());
    let mut doc = service_document();
    apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    let first = doc.vms.remove(0);
    doc.vms[0].config.services = first.config.services;
    let before = runtime.service_maps(&owner).await.unwrap().remove(0);
    assert!(
        preflight(&runtime, &owner, &doc)
            .await
            .unwrap_err()
            .to_string()
            .contains("outside this manifest")
    );
    let error = crate::apply_service_catalog(&runtime, &owner, &doc, crate::vms::SERVER_IMPORT)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("outside this manifest"),
        "{error}"
    );
    let after = runtime.service_maps(&owner).await.unwrap().remove(0);
    assert_eq!(before.attachments[0].vm_id, after.attachments[0].vm_id);
    assert_eq!(before.revision, after.revision);
}
