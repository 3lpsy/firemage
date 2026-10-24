use crate::{Runtime, edit::CatalogUpdate};
use firemage_wire::{CatalogServiceMap, ServiceMapUpdate};
use serde_json::json;
use std::sync::atomic::Ordering;

async fn failed_update() -> (
    tempfile::TempDir,
    std::net::TcpListener,
    Runtime,
    String,
    CatalogServiceMap,
    CatalogUpdate,
) {
    let directory = tempfile::tempdir().unwrap();
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            service_map_policy: Some(
                serde_json::from_value(json!({
                    "enabled":true,"worker_uid":65534,"worker_gid":65534,
                    "grants":[{"addresses":["127.0.0.1/32"],
                        "ports":[{"first":port,"last":port}],"modes":["tcp"]}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    let map = runtime
        .create_service_map(
            &owner,
            serde_json::from_value(json!({
                "definition":{"alias":"busy", "enabled":true,
                    "listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":port}},
                    "routes":[{"name":"ssh","guest_port":22}]}
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let journal = runtime
        .begin_catalog_update(
            "services",
            &map.id,
            &owner,
            map.revision.to_string(),
            (map.revision + 1).to_string(),
            &[],
        )
        .unwrap();
    let mut definition = map.definition;
    definition.routes[0].guest_port = 2222;
    // Enter the postcommit phase directly; the occupied real listener fails before worker spawn.
    firemage_queries::update_service_map(
        &runtime.db,
        &owner,
        &map.id,
        &ServiceMapUpdate {
            revision: map.revision,
            definition,
            bindings: None,
        },
    )
    .await
    .unwrap();
    runtime.services.enabled.store(true, Ordering::Release);
    let error = runtime
        .apply_service_catalog_update(journal.clone())
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("Reload the service map"),
        "{error:#}"
    );
    assert!(!error.to_string().contains("Refresh an affected VM"));
    let map = runtime.service_map(&owner, &map.id).await.unwrap();
    assert_eq!(map.revision, 2);
    (directory, occupied, runtime, owner, map, journal)
}

#[tokio::test]
async fn unbound_failed_update_retains_one_journal_until_disabled_or_retried() {
    let (_directory, _occupied, runtime, owner, map, journal) = failed_update().await;
    assert!(
        runtime
            .begin_catalog_update("services", &map.id, &owner, "2".into(), "3".into(), &[])
            .is_err()
    );
    for _ in 0..2 {
        runtime.recover_catalog_updates().await.unwrap();
        let pending = runtime.catalog_updates().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].operation, journal.operation);
        assert!(pending[0].error.is_some());
        assert_eq!(
            runtime.service_map(&owner, &map.id).await.unwrap().revision,
            2
        );
    }
    let mut definition = map.definition.clone();
    definition.enabled = false;
    let disabled = runtime
        .update_service_map(
            &owner,
            &map.id,
            ServiceMapUpdate {
                revision: map.revision,
                definition,
                bindings: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(disabled.revision, 3);
    assert!(!disabled.definition.enabled);
    assert!(runtime.catalog_updates().unwrap().is_empty());
    runtime.recover_catalog_updates().await.unwrap();
    runtime
        .delete_service_map(&owner, &map.id, disabled.revision)
        .await
        .unwrap();
}

#[tokio::test]
async fn unbound_pending_update_checks_owner_revision_and_witness_before_retiring() {
    let (_directory, _occupied, runtime, owner, map, mut journal) = failed_update().await;
    let other = firemage_queries::add_user(&runtime.db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let mut definition = map.definition.clone();
    definition.enabled = false;
    for (request_owner, revision) in [(&other, map.revision), (&owner, map.revision - 1)] {
        let error = runtime
            .update_service_map(
                request_owner,
                &map.id,
                ServiceMapUpdate {
                    revision,
                    definition: definition.clone(),
                    bindings: None,
                },
            )
            .await
            .unwrap_err();
        if request_owner == &other {
            assert!(error.is::<firemage_queries::NotFound>());
        } else {
            assert!(error.is::<firemage_queries::CatalogRevisionConflict>());
        }
        assert!(
            runtime
                .delete_service_map(request_owner, &map.id, revision)
                .await
                .is_err()
        );
        assert_eq!(
            runtime.catalog_updates().unwrap()[0].operation,
            journal.operation
        );
    }
    journal.before = "8".into();
    journal.after = "9".into();
    runtime.save_catalog_update(&journal).unwrap();
    assert!(
        runtime
            .update_service_map(
                &owner,
                &map.id,
                ServiceMapUpdate {
                    revision: map.revision,
                    definition,
                    bindings: None,
                }
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("outside its incomplete update")
    );
    assert!(
        runtime
            .delete_service_map(&owner, &map.id, map.revision)
            .await
            .is_err()
    );
    assert_eq!(
        runtime.catalog_updates().unwrap()[0].operation,
        journal.operation
    );
    assert_eq!(
        runtime.service_map(&owner, &map.id).await.unwrap().revision,
        map.revision
    );
}

#[tokio::test]
async fn failed_unbound_map_can_be_deleted_even_while_its_port_remains_busy() {
    let (_directory, _occupied, runtime, owner, map, _journal) = failed_update().await;
    runtime
        .delete_service_map(&owner, &map.id, map.revision)
        .await
        .unwrap();
    assert!(runtime.catalog_updates().unwrap().is_empty());
    assert!(
        runtime
            .service_map(&owner, &map.id)
            .await
            .unwrap_err()
            .is::<firemage_queries::NotFound>()
    );
    assert!(!runtime.services.errors.lock().await.contains_key(&map.id));
}

#[tokio::test]
async fn recovery_retires_unbound_update_after_delete_commit_before_journal_cleanup() {
    let (_directory, _occupied, runtime, owner, map, _journal) = failed_update().await;
    firemage_queries::delete_service_map(&runtime.db, &owner, &map.id, map.revision)
        .await
        .unwrap();
    assert_eq!(runtime.catalog_updates().unwrap().len(), 1);
    runtime.recover_catalog_updates().await.unwrap();
    assert!(runtime.catalog_updates().unwrap().is_empty());
    runtime.recover_catalog_updates().await.unwrap();
    assert!(
        runtime
            .service_map(&owner, &map.id)
            .await
            .unwrap_err()
            .is::<firemage_queries::NotFound>()
    );
}

#[tokio::test]
async fn malformed_retry_preserves_previous_committed_activation_failure() {
    let (_directory, _occupied, runtime, owner, map, journal) = failed_update().await;
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"target"})).unwrap(),
        )
        .await
        .unwrap();
    let mut definition = map.definition;
    definition.enabled = false;
    let error = runtime
        .update_service_map(
            &owner,
            &map.id,
            ServiceMapUpdate {
                revision: map.revision,
                definition,
                bindings: Some(vec![firemage_wire::ServiceBinding {
                    vm_id: vm.id,
                    route_id: uuid::Uuid::new_v4().to_string(),
                }]),
            },
        )
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("invalid or duplicate service route binding"),
        "{error:#}"
    );
    let pending = runtime.catalog_updates().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].operation, journal.operation);
    assert_eq!(pending[0].before, journal.before);
    assert_eq!(pending[0].after, journal.after);
    assert!(pending[0].vms.is_empty());
    runtime.recover_catalog_updates().await.unwrap();
    assert_eq!(runtime.catalog_updates().unwrap().len(), 1);
    assert_eq!(
        runtime.service_map(&owner, &map.id).await.unwrap().revision,
        2
    );
}

#[tokio::test]
async fn retry_journal_recovers_the_saved_revision_on_either_side_of_commit() {
    for committed in [false, true] {
        let (_directory, _occupied, runtime, owner, map, journal) = failed_update().await;
        let successor = runtime
            .advance_catalog_update(&journal, "2".into(), "3".into(), &[])
            .unwrap();
        assert_eq!(successor.operation, journal.operation);
        if committed {
            let mut definition = map.definition;
            definition.enabled = false;
            firemage_queries::update_service_map(
                &runtime.db,
                &owner,
                &map.id,
                &ServiceMapUpdate {
                    revision: map.revision,
                    definition,
                    bindings: None,
                },
            )
            .await
            .unwrap();
        }
        runtime.recover_catalog_updates().await.unwrap();
        if committed {
            assert!(runtime.catalog_updates().unwrap().is_empty());
            assert_eq!(
                runtime.service_map(&owner, &map.id).await.unwrap().revision,
                3
            );
        } else {
            let pending = runtime.catalog_updates().unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].operation, journal.operation);
            assert!(pending[0].error.is_some());
            assert_eq!(
                runtime.service_map(&owner, &map.id).await.unwrap().revision,
                2
            );
        }
    }
}

#[tokio::test]
async fn pending_update_that_affected_a_vm_cannot_be_superseded_as_unbound() {
    let (_directory, _occupied, runtime, owner, map, journal) = failed_update().await;
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"previous-target"})).unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    runtime
        .advance_catalog_update(
            &journal,
            journal.before.clone(),
            journal.after.clone(),
            &[row],
        )
        .unwrap();
    let mut definition = map.definition;
    definition.enabled = false;
    assert!(
        runtime
            .update_service_map(
                &owner,
                &map.id,
                ServiceMapUpdate {
                    revision: map.revision,
                    definition,
                    bindings: None,
                }
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("Refresh an affected VM")
    );
    assert!(
        runtime
            .delete_service_map(&owner, &map.id, map.revision)
            .await
            .unwrap_err()
            .to_string()
            .contains("Refresh an affected VM")
    );
    assert_eq!(runtime.catalog_updates().unwrap().len(), 1);
    assert_eq!(
        runtime.service_map(&owner, &map.id).await.unwrap().revision,
        2
    );
}

/// A stored map keeps its alias and any route name it holds, whatever the route IDs; new
/// route names and renamed aliases follow the 0.23 rule.
#[test]
fn service_names_keep_stored_values_and_check_new_ones() {
    let definition = |alias: &str, routes: &[&str]| -> firemage_wire::ServiceMapDefinition {
        let routes: Vec<_> = routes
            .iter()
            .map(|name| json!({"name": name, "guest_port": 22}))
            .collect();
        serde_json::from_value(json!({"alias": alias, "enabled": true,
            "listener": {"mode": "tcp", "bind": {"address": "127.0.0.1", "port": 2200}},
            "routes": routes}))
        .unwrap()
    };
    let check = super::references::ensure_service_names;
    let stored = definition("web_app", &["api_v1"]);
    check(&definition("web_app", &["api_v1", "api-v2"]), Some(&stored)).unwrap();
    for (changed, expected) in [
        (definition("web_app", &["api_v2"]), "service route name"),
        (definition("web_app2", &["api_v1"]), "service map name"),
    ] {
        let error = check(&changed, Some(&stored)).unwrap_err().to_string();
        assert!(error.starts_with(expected), "{error}");
    }
    assert!(check(&stored, None).is_err());
}
