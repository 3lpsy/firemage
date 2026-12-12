use crate::Runtime;
use firemage_wire::{
    EgressPolicyInput, EgressPolicyUpdate, UpstreamProxyInput, VmConfigImport, VmSpec,
};
use serde_json::json;

mod socks;

async fn fixture() -> (tempfile::TempDir, Runtime, String) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap()
        .id;
    firemage_queries::insert_network(&db, &owner, "private", json!({"name":"private","subnet":"10.42.0.0/24","gateway":"10.42.0.1","policy":{"mode":"firemage-only"}}).to_string()).await.unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    (directory, runtime, owner)
}
fn spec(name: &str, address: &str) -> VmSpec {
    serde_json::from_value(json!({"name":name,"network":{"network":"private","address":address,"mac":"02:00:00:00:00:02"}})).unwrap()
}
fn policy(alias: &str) -> EgressPolicyInput {
    serde_json::from_value(json!({"alias":alias,"policy":{"http":{"port":3128,"rules":[]}}}))
        .unwrap()
}

#[tokio::test]
async fn shared_policy_references_survive_rename_and_export_by_alias() {
    let (_dir, runtime, owner) = fixture().await;
    let stored = runtime
        .create_egress_policy(&owner, policy("review"))
        .await
        .unwrap();
    let mut first = spec("first", "10.42.0.2");
    first.egress_policies = vec![stored.id.clone()].into();
    let first = runtime.define(&owner, first).await.unwrap();
    let mut second = spec("second", "10.42.0.3");
    second.network.as_mut().unwrap().mac = Some("02:00:00:00:00:03".into());
    second.egress_policies = vec![stored.id.clone()].into();
    let second = runtime.define(&owner, second).await.unwrap();
    assert!(
        runtime
            .delete_egress_policy(&owner, &stored.id)
            .await
            .is_err()
    );
    let renamed = runtime
        .update_egress_policy(
            &owner,
            &stored.id,
            EgressPolicyUpdate {
                revision: stored.revision as u64,
                input: policy("renamed"),
            },
        )
        .await
        .unwrap();
    assert_eq!(renamed.id, stored.id);
    let generation = runtime
        .egress_status(&owner, &first.id)
        .await
        .unwrap()
        .desired_generation
        .unwrap();
    assert_eq!(generation.policies[0].revision, renamed.revision as u64);

    let exported = runtime
        .export_vm_config(&owner, &first.id, false)
        .await
        .unwrap();
    assert!(exported.contains("egress_policy_aliases = [\"renamed\"]"));
    assert!(!exported.contains(&stored.id));
    let (imported, _) = runtime
        .resolve_vm_config(
            &owner,
            &VmConfigImport {
                toml: exported,
                name: Some("imported".into()),
                keep_address: false,
                rebuild: false,
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        imported.egress_policies.first().map(String::as_str),
        Some(stored.id.as_str())
    );
    runtime
        .assign_egress_policy(&owner, &first.id, None)
        .await
        .unwrap();
    assert!(
        runtime
            .delete_egress_policy(&owner, &stored.id)
            .await
            .is_err()
    );
    runtime
        .assign_egress_policy(&owner, &second.id, None)
        .await
        .unwrap();
    runtime
        .delete_egress_policy(&owner, &stored.id)
        .await
        .unwrap();
}

#[tokio::test]
async fn migration_preserves_independent_inline_policies_and_live_state() {
    let (_dir, runtime, owner) = fixture().await;
    let mut ids = Vec::new();
    for (name, address) in [("one", "10.42.0.2"), ("two", "10.42.0.3")] {
        let mut vm = spec(name, address);
        let mut input = policy("unused").policy;
        input.http.as_mut().unwrap().port = 9128;
        vm.egress = Some(input);
        let row = firemage_queries::insert_vm(
            &runtime.db,
            &owner,
            name,
            serde_json::to_string(&vm).unwrap(),
            format!("/tmp/{name}.sock"),
        )
        .await
        .unwrap();
        let row = firemage_queries::set_vm_state(
            &runtime.db,
            row,
            "running",
            Some("existing message".into()),
            None,
        )
        .await
        .unwrap();
        ids.push(row.id);
    }
    runtime.migrate_egress_catalog().await.unwrap();
    runtime.migrate_egress_catalog().await.unwrap();
    assert_eq!(
        firemage_queries::egress_policies(&runtime.db, Some(&owner))
            .await
            .unwrap()
            .len(),
        2
    );
    let mut policies = Vec::new();
    for id in ids {
        let row = firemage_queries::vm(&runtime.db, &owner, &id)
            .await
            .unwrap();
        assert_eq!(row.state, "running");
        assert_eq!(row.error.as_deref(), Some("existing message"));
        let spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
        assert!(spec.egress.is_none());
        assert_eq!(spec.egress_http_port, 9128);
        policies.push(spec.egress_policies.first().unwrap().clone());
    }
    assert_ne!(policies[0], policies[1]);
}

#[tokio::test]
async fn stopped_vm_custom_port_conflict_rejects_shared_policy_update() {
    let (_dir, runtime, owner) = fixture().await;
    let stored = runtime
        .create_egress_policy(&owner, policy("review"))
        .await
        .unwrap();
    let mut vm = spec("review", "10.42.0.2");
    vm.egress_policies = vec![stored.id.clone()].into();
    vm.egress_http_port = 9128;
    runtime.define(&owner, vm).await.unwrap();
    let mut input = policy("review");
    input.policy.tunnels.push(serde_json::from_value(json!({"name":"database","listen_port":9128,"target_host":"database.example.com","target_port":5432,"connection":{"route":{"mode":"direct"}}})).unwrap());
    assert!(
        runtime
            .update_egress_policy(
                &owner,
                &stored.id,
                EgressPolicyUpdate {
                    revision: stored.revision as u64,
                    input
                }
            )
            .await
            .is_err()
    );
    assert_eq!(
        firemage_queries::egress_policy(&runtime.db, &owner, &stored.id)
            .await
            .unwrap()
            .revision,
        stored.revision
    );
}

#[tokio::test]
async fn proxy_ca_reference_is_checked_at_authoring_and_value_at_connection() {
    let (_dir, runtime, owner) = fixture().await;
    runtime
        .secrets()
        .await
        .unwrap()
        .put(
            &owner,
            "invalid-ca",
            "-----BEGIN CERTIFICATE-----\ninvalid\n-----END CERTIFICATE-----",
        )
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let input: UpstreamProxyInput = serde_json::from_value(json!({"alias":"proxy","proxy":{"url":format!("https://{}", listener.local_addr().unwrap())},"ca_secret":"missing-ca"})).unwrap();
    assert!(
        runtime
            .create_upstream_proxy(&owner, input.clone())
            .await
            .is_err()
    );
    let mut input = input;
    input.ca_secret = Some("invalid-ca".into());
    let row = runtime.create_upstream_proxy(&owner, input).await.unwrap();
    let proxy = runtime.resolve_catalog_proxy(&owner, &row).await.unwrap();
    let secrets = runtime.egress_secrets(&owner).await.unwrap();
    let target = firemage_outbound::transport::Target::Name("destination.example.com".into(), 443);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        firemage_outbound::transport::connect(&target, Some(&proxy), secrets.as_ref()),
    )
    .await
    .expect("invalid CA fails without a TLS handshake");
    assert!(result.is_err());
    let (mut accepted, _) = listener.accept().await.unwrap();
    let mut bytes = [0; 1];
    assert_eq!(
        tokio::io::AsyncReadExt::read(&mut accepted, &mut bytes)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn restricted_guest_bootstrap_exists_without_initial_policy() {
    let (_dir, runtime, owner) = fixture().await;
    let files = runtime
        .seed_files(&owner, &spec("review", "10.42.0.2"))
        .await
        .unwrap();
    assert!(files.iter().any(|file| file.path == "firemage/ca.pem"));
    // Only managed OCI images get the system trust step.
    assert!(!files.iter().any(|file| file.path == "firemage/trust-ca.sh"));
    let environment = files
        .iter()
        .find(|file| file.path == "firemage/environment.sh")
        .unwrap();
    assert!(environment.content.contains("http://10.42.0.1:3128"));
    for name in ["no_proxy", "NO_PROXY"] {
        assert!(
            environment
                .content
                .contains(&format!("export {name}='localhost,127.0.0.1,::1'\n"))
        );
    }
    // An explicit value wins and mirrors to the other case; proxy variables stay Firemage-owned.
    let mut explicit = spec("explicit", "10.42.0.3");
    explicit.environment = serde_json::from_value(
        json!({"no_proxy":".internal.example","https_proxy":"http://other:1"}),
    )
    .unwrap();
    let files = runtime.seed_files(&owner, &explicit).await.unwrap();
    let environment = &files
        .iter()
        .find(|file| file.path == "firemage/environment.sh")
        .unwrap()
        .content;
    for name in ["no_proxy", "NO_PROXY"] {
        assert!(environment.contains(&format!("export {name}='.internal.example'\n")));
    }
    assert!(environment.contains("export https_proxy='http://10.42.0.1:3128'\n"));
}

#[tokio::test]
async fn live_update_rechecks_a_vm_that_changed_while_waiting_for_its_lock() {
    let (_dir, runtime, owner) = fixture().await;
    let vm = runtime
        .define(&owner, spec("review", "10.42.0.2"))
        .await
        .unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let stale = firemage_queries::set_vm_state(&runtime.db, row, "failed", None, None)
        .await
        .unwrap();
    firemage_queries::set_vm_state(&runtime.db, stale.clone(), "running", None, None)
        .await
        .unwrap();
    let _guard = runtime.lock(&vm.id).await;
    let result = runtime.live_change(stale, None).await;
    assert!(
        result.is_err(),
        "a previously failed VM must not skip live validation after restarting"
    );
    assert_eq!(
        firemage_queries::vm(&runtime.db, &owner, &vm.id)
            .await
            .unwrap()
            .state,
        "unknown"
    );
}

#[tokio::test]
async fn unchanged_policy_retries_failed_recovery_instead_of_reporting_success() {
    let (_dir, runtime, owner) = fixture().await;
    let stored = runtime
        .create_egress_policy(&owner, policy("review"))
        .await
        .unwrap();
    let mut definition = spec("review", "10.42.0.2");
    definition.egress_policies = vec![stored.id.clone()].into();
    let vm = runtime.define(&owner, definition).await.unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    firemage_queries::set_vm_state(&runtime.db, row, "running", None, None)
        .await
        .unwrap();
    runtime.recover_egress().await.unwrap();
    // Older servers recorded this error without a recovery marker.
    std::fs::remove_file(runtime.egress_pending(&vm.id)).unwrap();
    let result = runtime
        .update_egress_policy(
            &owner,
            &stored.id,
            EgressPolicyUpdate {
                revision: stored.revision as u64,
                input: policy("review"),
            },
        )
        .await;
    assert!(
        result.is_err(),
        "saving the unchanged policy must verify the blocked VM before reporting success"
    );
    assert_eq!(
        firemage_queries::egress_policy(&runtime.db, &owner, &stored.id)
            .await
            .unwrap()
            .revision,
        stored.revision
    );
}

#[tokio::test]
async fn rejected_vm_definition_does_not_create_inline_catalog_resources() {
    let (_dir, runtime, owner) = fixture().await;
    runtime
        .define(&owner, spec("first", "10.42.0.2"))
        .await
        .unwrap();
    let mut duplicate = spec("duplicate", "10.42.0.2");
    duplicate.egress = Some(policy("unused").policy);
    assert!(runtime.define(&owner, duplicate).await.is_err());
    assert!(
        firemage_queries::egress_policies(&runtime.db, Some(&owner))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn deleting_vm_removes_its_pending_egress_recovery() {
    let (_dir, runtime, owner) = fixture().await;
    let vm = runtime
        .define(&owner, spec("review", "10.42.0.2"))
        .await
        .unwrap();
    runtime.mark_egress_pending(&vm.id).unwrap();
    runtime.delete(&owner, &vm.id).await.unwrap();
    assert!(!runtime.egress_pending(&vm.id).exists());
}

#[tokio::test]
async fn mixed_routes_resolve_each_proxy_and_replacement_without_changing_neighbors() {
    use firemage_wire::{EgressPolicy, UpstreamRoute};
    let (_dir, runtime, owner) = fixture().await;
    let default = firemage_wire::UpstreamProxy {
        ca_secret: None,
        udp: None,
        delegated_dns_hosts: Default::default(),
        dns: firemage_wire::DestinationDns::Proxy,
        url: "http://default.example:3128".into(),
        username: None,
        password: None,
        ca_pem: None,
    };
    let mut ids = Vec::new();
    for alias in ["first", "second"] {
        let input: UpstreamProxyInput = serde_json::from_value(
            json!({"alias":alias,"proxy":{"url":format!("http://{alias}.example:3128")}}),
        )
        .unwrap();
        ids.push(
            runtime
                .create_upstream_proxy(&owner, input)
                .await
                .unwrap()
                .id,
        );
    }
    let configured: EgressPolicy = serde_json::from_value(json!({"http":{"rules":[
        {"host":"first.example","connection":{"route":{"mode":"proxy","proxy":ids[0]}}},
        {"host":"second.example","connection":{"route":{"mode":"proxy","proxy":ids[1]}}},
        {"host":"direct.example","connection":{"route":{"mode":"direct"}}},
        {"host":"another-direct.example","connection":{"route":{"mode":"direct"}}},
        {"host":"deny.example","action":"deny"}]},
        "tunnels":[{"name":"db","listen_port":5432,"target_host":"db.example","target_port":5432,"connection":{"route":{"mode":"proxy","proxy":ids[1]}}}]})).unwrap();
    let mut policy = configured.clone();
    let replacement = firemage_wire::UpstreamProxy {
        ca_secret: None,
        udp: None,
        delegated_dns_hosts: Default::default(),
        dns: firemage_wire::DestinationDns::Proxy,
        url: "http://replacement.example:3128".into(),
        ..default.clone()
    };
    runtime
        .resolve_policy_routes(&owner, &mut policy, Some((&ids[0], &replacement)))
        .await
        .unwrap();
    let rules = &policy.http.as_ref().unwrap().rules;
    assert_eq!(
        rules[0]
            .upstream
            .as_ref()
            .unwrap()
            .resolved_proxy()
            .unwrap()
            .unwrap()
            .url,
        replacement.url
    );
    assert_eq!(
        rules[1]
            .upstream
            .as_ref()
            .unwrap()
            .resolved_proxy()
            .unwrap()
            .unwrap()
            .url,
        "http://second.example:3128"
    );
    assert_eq!(rules[2].upstream, Some(UpstreamRoute::Direct));
    assert_eq!(rules[3].upstream, Some(UpstreamRoute::Direct));
    assert!(rules[4].upstream.is_none());
    assert_eq!(policy.tunnels[0].upstream, rules[1].upstream);
    let foreign = firemage_queries::add_user(&runtime.db, "foreign".into(), None, true, None)
        .await
        .unwrap()
        .id;
    assert!(
        runtime
            .resolve_policy_routes(
                &foreign,
                &mut configured.clone(),
                Some((&ids[0], &replacement))
            )
            .await
            .is_err()
    );
    let mut absent = configured.clone();
    absent
        .map_proxy_references(|_| Ok(uuid::Uuid::new_v4().to_string()))
        .unwrap();
    assert!(
        runtime
            .resolve_policy_routes(&owner, &mut absent, None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn per_rule_status_exposes_proxy_identity_without_credentials() {
    let (_dir, runtime, owner) = fixture().await;
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "status-secret", "private-upstream-password")
        .await
        .unwrap();
    let proxy: UpstreamProxyInput = serde_json::from_value(json!({"alias":"status-proxy","proxy":{
        "url":"http://proxy.example:3128","username":"private-upstream-user","password":{"secret":"status-secret"}}})).unwrap();
    let proxy = runtime.create_upstream_proxy(&owner, proxy).await.unwrap();
    let input: EgressPolicyInput =
        serde_json::from_value(json!({"alias":"status-policy","policy":{"http":{"rules":[
        {"host":"proxy.example","connection":{"route":{"mode":"proxy","proxy":proxy.id}}},
        {"host":"direct.example","connection":{"route":{"mode":"direct"}}}]}}}))
        .unwrap();
    let policy = runtime.create_egress_policy(&owner, input).await.unwrap();
    let mut vm = spec("status", "10.42.0.2");
    vm.egress_policies = vec![policy.id].into();
    let vm = runtime.define(&owner, vm).await.unwrap();
    let status = runtime.egress_status(&owner, &vm.id).await.unwrap();
    assert_eq!(
        status.http_routes[0].proxy_alias.as_deref(),
        Some("status-proxy")
    );
    assert_eq!(status.http_routes[1].mode, "direct");
    let encoded = serde_json::to_string(&status).unwrap();
    for secret in [
        "private-upstream-user",
        "private-upstream-password",
        "status-secret",
    ] {
        assert!(!encoded.contains(secret));
    }
}

#[tokio::test]
async fn inline_tunnel_import_preserves_boot_proxy_port_when_http_is_disabled() {
    let (_dir, runtime, owner) = fixture().await;
    let mut vm = spec("inline-tunnel", "10.42.0.2");
    vm.egress_http_port = 9128;
    vm.egress = Some(
        serde_json::from_value(json!({"tunnels":[{
            "name":"ssh", "listen_port":15022, "target_host":"example.com", "target_port":22,
            "connection":{"route":{"mode":"direct"}}
        }]}))
        .unwrap(),
    );
    assert_eq!(vm.guest_proxy_port(), 9128);
    runtime
        .normalize_egress(&owner, &mut vm, None)
        .await
        .unwrap();
    assert_eq!(vm.guest_proxy_port(), 9128);
    assert_eq!(vm.egress_http_port, 9128);
}

#[tokio::test]
async fn unix_grants_are_owner_scoped_before_import_and_connect_locally() {
    let (_dir, mut runtime, owner) = fixture().await;
    runtime.config.unix_tunnel_grants = Some(firemage_config::UnixTunnelGrants(vec![
        firemage_unix_tunnel::Grant {
            name: "device".into(),
            path: "/run/firemage-absent-test.socket".into(),
            owners: vec![owner.clone()],
            uid: 1000,
            gid: 1000,
            peer_uid: Some(0),
        },
    ]));
    let unix: firemage_wire::EgressPolicy = serde_json::from_value(json!({"tunnels":[{
        "name":"device", "listen_port":27015, "target_unix":"device"
    }]}))
    .unwrap();
    let stored = runtime
        .create_egress_policy(
            &owner,
            EgressPolicyInput {
                alias: "unix".into(),
                policy: unix.clone(),
            },
        )
        .await
        .unwrap();
    let mut resolved = unix.clone();
    runtime
        .resolve_policy_routes(&owner, &mut resolved, None)
        .await
        .unwrap();
    assert_eq!(
        resolved.tunnels[0].upstream,
        Some(firemage_wire::UpstreamRoute::Direct)
    );
    let owned = &runtime.unix_tunnel_grants(&owner, false)[0];
    assert_eq!((owned.name.as_str(), owned.peer_uid), ("device", None));
    let administered = &runtime.unix_tunnel_grants(&owner, true)[0];
    assert_eq!(
        (
            administered.peer_uid,
            administered.peer_uid_source.as_deref()
        ),
        (Some(0), Some("configured"))
    );
    assert!(
        runtime
            .unix_tunnel_grants("22222222-2222-4222-8222-222222222222", true)
            .is_empty()
    );
    assert!(
        runtime
            .create_egress_policy(
                "22222222-2222-4222-8222-222222222222",
                EgressPolicyInput {
                    alias: "denied".into(),
                    policy: unix.clone()
                }
            )
            .await
            .is_err()
    );

    let mut vm = spec("unix", "10.42.0.2");
    vm.egress_policies = vec![stored.id.clone()].into();
    let row = runtime.define(&owner, vm).await.unwrap();
    runtime.config.unix_tunnel_grants = None;
    let status = runtime.egress_status(&owner, &row.id).await.unwrap();
    assert_eq!(status.tunnels[0].target_unix.as_deref(), Some("device"));
    assert_eq!(
        status.tunnels[0].socket_status.as_deref(),
        Some("unavailable")
    );
    runtime
        .assign_egress_policy(&owner, &row.id, None)
        .await
        .unwrap();
    runtime
        .update_egress_policy(
            &owner,
            &stored.id,
            EgressPolicyUpdate {
                revision: stored.revision as u64,
                input: EgressPolicyInput {
                    alias: "repaired".into(),
                    policy: Default::default(),
                },
            },
        )
        .await
        .unwrap();

    let mut vm = spec("denied-import", "10.42.0.3");
    vm.egress = Some(unix);
    vm.egress.as_mut().unwrap().tunnels.push(
        serde_json::from_value(json!({
            "name":"tcp","listen_port":27016,"target_host":"example.com","target_port":80,
            "connection":{"route":{"mode":"direct"}}
        }))
        .unwrap(),
    );
    let policies_before = firemage_queries::egress_policies(&runtime.db, Some(&owner))
        .await
        .unwrap()
        .len();
    assert!(
        runtime
            .normalize_egress(&owner, &mut vm, None)
            .await
            .is_err()
    );
    assert!(
        firemage_queries::upstream_proxies(&runtime.db, Some(&owner))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        firemage_queries::egress_policies(&runtime.db, Some(&owner))
            .await
            .unwrap()
            .len(),
        policies_before
    );
}

#[tokio::test]
async fn ordered_attachments_preserve_references_exports_and_legacy_update_guards() {
    let (_dir, runtime, owner) = fixture().await;
    let first = runtime
        .create_egress_policy(&owner, policy("first"))
        .await
        .unwrap();
    let second = runtime
        .create_egress_policy(&owner, policy("second"))
        .await
        .unwrap();
    let mut definition = spec("ordered", "10.42.0.2");
    definition.egress_policies = vec![first.id.clone(), second.id.clone()].into();
    let vm = runtime.define(&owner, definition.clone()).await.unwrap();
    for policy in [&first, &second] {
        assert_eq!(
            firemage_queries::policy_vms(&runtime.db, &owner, &policy.id)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            runtime
                .delete_egress_policy(&owner, &policy.id)
                .await
                .is_err()
        );
    }
    let export = runtime
        .export_vm_config(&owner, &vm.id, false)
        .await
        .unwrap();
    let doc: firemage_wire::VmConfigDocument = toml::from_str(&export).unwrap();
    assert_eq!(&*doc.egress_policy_aliases, &["first", "second"]);
    let (imported, _) = runtime
        .resolve_vm_config(
            &owner,
            &VmConfigImport {
                toml: export,
                name: Some("copy".into()),
                keep_address: false,
                rebuild: false,
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(imported.egress_policies, definition.egress_policies);
    let mut old = serde_json::to_value(&definition).unwrap();
    old.as_object_mut().unwrap().remove("egress_policies");
    old["egress_policy"] = json!(first.id);
    let old: VmSpec = serde_json::from_value(old).unwrap();
    let error = runtime.update(&owner, &vm.id, old).await.unwrap_err();
    assert!(
        error.to_string().contains("multiple egress policies"),
        "{error:#}"
    );
    assert!(
        runtime
            .assign_egress_policy(&owner, &vm.id, Some(first.id.clone()))
            .await
            .is_err()
    );
    let changed = runtime
        .assign_egress_policies(&owner, &vm.id, vec![second.id.clone(), first.id.clone()])
        .await
        .unwrap();
    assert_eq!(
        &*changed.spec.egress_policies,
        &[second.id.clone(), first.id.clone()]
    );
    let status = runtime.egress_status(&owner, &vm.id).await.unwrap();
    let desired = status.desired_generation.unwrap();
    assert_eq!(
        desired
            .policies
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        vec![second.id.as_str(), first.id.as_str()]
    );
    assert!(status.applied_generation.is_none());
    runtime
        .assign_egress_policies(&owner, &vm.id, vec![first.id.clone()])
        .await
        .unwrap();
    runtime
        .delete_egress_policy(&owner, &second.id)
        .await
        .unwrap();
    assert!(
        runtime
            .delete_egress_policy(&owner, &first.id)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn policy_edit_validates_conflicts_against_the_whole_attachment_list() {
    let (_dir, runtime, owner) = fixture().await;
    let tunnel = |alias: &str, name: &str| {
        serde_json::from_value::<EgressPolicyInput>(json!({"alias":alias,"policy":{"tunnels":[{"name":name,"listen_port":if name=="first" {9000} else {9001},"target_host":"api.example","target_port":443,"connection":{"route":{"mode":"direct"}}}]}})).unwrap()
    };
    let first = runtime
        .create_egress_policy(&owner, tunnel("first", "first"))
        .await
        .unwrap();
    let second = runtime
        .create_egress_policy(&owner, tunnel("second", "second"))
        .await
        .unwrap();
    let mut definition = spec("conflict", "10.42.0.2");
    definition.egress_policies = vec![first.id.clone(), second.id.clone()].into();
    runtime.define(&owner, definition).await.unwrap();
    let error = runtime
        .update_egress_policy(
            &owner,
            &second.id,
            EgressPolicyUpdate {
                revision: second.revision as u64,
                input: tunnel("second", "first"),
            },
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("conflicts"), "{error:#}");
    assert_eq!(
        firemage_queries::egress_policy(&runtime.db, &owner, &second.id)
            .await
            .unwrap()
            .revision,
        second.revision
    );
}

#[tokio::test]
async fn socks_udp_relays_require_matching_host_owner_and_proxy_grants() {
    let (_dir, mut runtime, owner) = fixture().await;
    let input = serde_json::from_value(json!({"alias":"udp", "proxy":{
        "url":"socks5://proxy.example:1080", "udp":{}
    }}))
    .unwrap();
    let row = runtime.create_upstream_proxy(&owner, input).await.unwrap();
    let resolve = runtime.resolve_catalog_proxy(&owner, &row).await.unwrap();
    assert!(resolve.udp.unwrap().approved_relays.is_empty());
    let grant = firemage_config::SocksUdpRelayGrant {
        owner: firemage_config::GrantOwner::Id(owner.clone()),
        proxy: firemage_config::GrantProxy::Id(row.id.clone()),
        relays: vec!["192.0.2.0/24".parse().unwrap()],
    };
    runtime.config.socks_udp_relay_grants = Some(vec![grant.clone()]);
    let resolve = runtime.resolve_catalog_proxy(&owner, &row).await.unwrap();
    assert_eq!(resolve.udp.unwrap().approved_relays, grant.relays);
    runtime.config.socks_udp_relay_grants.as_mut().unwrap()[0].owner =
        firemage_config::GrantOwner::Id("22222222-2222-4222-8222-222222222222".into());
    assert!(
        runtime
            .resolve_catalog_proxy(&owner, &row)
            .await
            .unwrap()
            .udp
            .unwrap()
            .approved_relays
            .is_empty()
    );
    runtime.config.socks_udp_relay_grants.as_mut().unwrap()[0].owner =
        firemage_config::GrantOwner::Id(owner.clone());
    runtime.config.socks_udp_relay_grants.as_mut().unwrap()[0].proxy =
        firemage_config::GrantProxy::Id("22222222-2222-4222-8222-222222222222".into());
    assert!(
        runtime
            .resolve_catalog_proxy(&owner, &row)
            .await
            .unwrap()
            .udp
            .unwrap()
            .approved_relays
            .is_empty()
    );
    assert_eq!(
        firemage_config::server_field("socks_udp_relay_grants")
            .unwrap()
            .access,
        firemage_config::FieldAccess::Locked
    );
}

#[tokio::test]
async fn name_grants_apply_to_the_named_owners_proxy_alias_only() {
    let (_dir, mut runtime, owner) = fixture().await;
    let other = firemage_queries::add_user(&runtime.db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let input: UpstreamProxyInput = serde_json::from_value(json!({"alias":"gateway", "proxy":{
        "url":"socks5://proxy.example:1080", "dns":"proxy", "udp":{}
    }}))
    .unwrap();
    let mine = runtime
        .create_upstream_proxy(&owner, input.clone())
        .await
        .unwrap();
    let theirs = runtime.create_upstream_proxy(&other, input).await.unwrap();
    runtime.config.outbound_dns_delegations = Some(vec![
        serde_json::from_value(json!({"owner_username":"operator", "proxy_alias":"gateway",
            "hosts":["git.example.com"]}))
        .unwrap(),
    ]);
    runtime.config.socks_udp_relay_grants = Some(vec![
        serde_json::from_value(json!({"owner_username":"operator", "proxy_alias":"gateway",
            "relays":["192.0.2.0/24"]}))
        .unwrap(),
    ]);
    let resolved = runtime.resolve_catalog_proxy(&owner, &mine).await.unwrap();
    assert!(resolved.delegated_dns_hosts.is_allowed("git.example.com"));
    let relays = resolved.udp.unwrap().approved_relays;
    assert_eq!(
        relays.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["192.0.2.0/24"]
    );
    let foreign = runtime
        .resolve_catalog_proxy(&other, &theirs)
        .await
        .unwrap();
    assert!(foreign.delegated_dns_hosts.is_empty());
    assert!(foreign.udp.unwrap().approved_relays.is_empty());
    // A grant follows its alias: once renamed away, the proxy loses both grants.
    let renamed = runtime
        .update_upstream_proxy(
            &owner,
            &mine.id,
            serde_json::from_value(
                json!({"revision":mine.revision, "alias":"renamed", "proxy":{
                    "url":"socks5://proxy.example:1080", "dns":"proxy", "udp":{}
                }}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let resolved = runtime
        .resolve_catalog_proxy(&owner, &renamed)
        .await
        .unwrap();
    assert!(resolved.delegated_dns_hosts.is_empty());
    assert!(resolved.udp.unwrap().approved_relays.is_empty());
}
