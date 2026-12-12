use firemage_runtime::Runtime;
use firemage_wire::{ServiceMapCreate, ServiceMapUpdate, ServiceState, VmConfigDocument, VmSpec};
use serde_json::json;

async fn runtime(port: u16) -> (Runtime, String, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let policy = serde_json::from_value(json!({"enabled":true,"grants":[{
        "addresses":["127.0.0.1/32"],"ports":[{"first":port,"last":port}],"modes":["tcp"]
    }]}))
    .unwrap();
    (
        Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                service_map_policy: Some(policy),
                ..Default::default()
            },
        ),
        user.id,
        directory,
    )
}
fn create(port: u16) -> ServiceMapCreate {
    serde_json::from_value(json!({"definition":{
        "alias":"shell","enabled":true,"listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":port}},
        "routes":[{"name":"ssh","guest_port":22}]
    }})).unwrap()
}

#[tokio::test]
async fn direct_catalog_persists_without_binding_or_launching_worker() {
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let (runtime, owner, _directory) = runtime(port).await;
    let map = runtime
        .create_service_map(&owner, create(port))
        .await
        .unwrap();
    assert_eq!(map.status.state, ServiceState::Waiting);
    assert!(map.status.error.is_none());
    let mut definition = map.definition.clone();
    definition.routes[0].guest_port = 2222;
    let changed = runtime
        .update_service_map(
            &owner,
            &map.id,
            ServiceMapUpdate {
                revision: map.revision,
                definition: definition.clone(),
                bindings: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.definition.routes[0].guest_port, 2222);
    assert!(
        runtime
            .update_service_map(
                &owner,
                &map.id,
                ServiceMapUpdate {
                    revision: map.revision,
                    definition,
                    bindings: None
                }
            )
            .await
            .is_err()
    );
    assert_eq!(
        runtime.service_map(&owner, &map.id).await.unwrap().revision,
        changed.revision
    );
    runtime
        .delete_service_map(&owner, &map.id, changed.revision)
        .await
        .unwrap();
}

#[tokio::test]
async fn vm_services_export_by_name_and_duplicate_does_not_steal_routes() {
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let (runtime, owner, _directory) = runtime(port).await;
    let map = runtime
        .create_service_map(&owner, create(port))
        .await
        .unwrap();
    let network = json!({"name":"private","subnet":"10.88.0.0/24","gateway":"10.88.0.1","policy":{"mode":"isolated"}});
    firemage_queries::insert_network(&runtime.db, &owner, "private", network.to_string())
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_value(json!({"name":"source", "network":{
        "network":"private","address":"10.88.0.2","mac":"02:00:00:00:00:02"
    },"services":[{"service_map_id":map.id,"route_id":map.definition.routes[0].id}]}))
    .unwrap();
    let vm = runtime.define(&owner, spec).await.unwrap();
    let export = runtime
        .export_vm_config(&owner, &vm.id, false)
        .await
        .unwrap();
    let document: VmConfigDocument = toml::from_str(&export).unwrap();
    assert_eq!(document.services[0].name, "shell");
    assert_eq!(document.services[0].route, "ssh");
    assert!(document.vm.services.is_empty());
    assert!(!export.contains(&map.id));
    assert!(
        runtime
            .delete_service_map(&owner, &map.id, map.revision)
            .await
            .is_err()
    );
    let duplicate = runtime.duplicate_vm(&owner, &vm.id, "copy").await.unwrap();
    assert!(duplicate.spec.services.is_empty());
    assert_eq!(
        runtime
            .service_map(&owner, &map.id)
            .await
            .unwrap()
            .attachments
            .len(),
        1
    );
}

#[tokio::test]
async fn delete_waits_for_in_flight_listener_reconciliation() {
    let (runtime, owner, _directory) = runtime(8080).await;
    let map = runtime
        .create_service_map(&owner, create(8080))
        .await
        .unwrap();
    let generation = runtime.lock(&format!("service-map:{}", map.id)).await;
    let deletion = runtime.delete_service_map(&owner, &map.id, map.revision);
    tokio::pin!(deletion);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), &mut deletion)
            .await
            .is_err()
    );
    assert!(runtime.service_map(&owner, &map.id).await.is_ok());
    drop(generation);
    deletion.await.unwrap();
    assert!(runtime.service_map(&owner, &map.id).await.is_err());
}
