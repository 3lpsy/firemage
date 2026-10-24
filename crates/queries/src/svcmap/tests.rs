use super::*;
use firemage_wire::{ServiceBinding, ServiceMapCreate, ServiceMapUpdate, VmSpec};
use serde_json::json;

async fn fixture() -> (crate::DatabaseConnection, String, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = crate::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    (db, owner, other)
}
fn input(alias: &str, port: u16) -> ServiceMapCreate {
    serde_json::from_value(json!({"definition":{
        "alias":alias,"listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":port}},
        "routes":[{"name":"ssh","guest_port":22}]
    }}))
    .unwrap()
}
async fn vm(db: &crate::DatabaseConnection, owner: &str, name: &str) -> firemage_orm::vms::Model {
    crate::insert_vm(
        db,
        owner,
        name,
        json!({"name":name,"network":{"network":"test","address":"10.77.1.2","mac":"02:00:00:00:00:02"}}).to_string(),
        format!("/tmp/{name}.sock"),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn binding_edits_are_atomic_and_owner_scoped() {
    let (db, owner, other) = fixture().await;
    let first = vm(&db, &owner, "first").await;
    let second = vm(&db, &owner, "second").await;
    let foreign = vm(&db, &other, "foreign").await;
    let mut input = input("shell", 2222);
    let route = input.definition.routes[0].id.clone();
    input.bindings = vec![ServiceBinding {
        route_id: route.clone(),
        vm_id: first.id.clone(),
    }];
    let map = insert_service_map(&db, &owner, &input).await.unwrap();
    let mut update = ServiceMapUpdate {
        revision: 1,
        definition: input.definition.clone(),
        bindings: Some(vec![ServiceBinding {
            route_id: route.clone(),
            vm_id: foreign.id,
        }]),
    };
    assert!(
        update_service_map(&db, &owner, &map.id, &update)
            .await
            .is_err()
    );
    assert_eq!(service_map(&db, &owner, &map.id).await.unwrap().revision, 1);
    assert_eq!(
        service_map_references(&db, &owner, &map.id).await.unwrap()[0].vm_id,
        first.id
    );
    update.bindings = Some(vec![ServiceBinding {
        route_id: route.clone(),
        vm_id: second.id.clone(),
    }]);
    update_service_map(&db, &owner, &map.id, &update)
        .await
        .unwrap();
    assert!(
        update_service_map(&db, &owner, &map.id, &update)
            .await
            .unwrap_err()
            .is::<crate::CatalogRevisionConflict>()
    );
    let previous: VmSpec =
        serde_json::from_str(&crate::vm(&db, &owner, &first.id).await.unwrap().spec).unwrap();
    assert!(previous.services.is_empty());
    assert_eq!(
        service_map_references(&db, &owner, &map.id).await.unwrap()[0].vm_id,
        second.id
    );
    assert!(
        delete_service_map(&db, &owner, &map.id, 2)
            .await
            .unwrap_err()
            .is::<crate::CatalogInUse>()
    );
    assert!(
        service_map(&db, &other, &map.id)
            .await
            .unwrap_err()
            .is::<crate::NotFound>()
    );
    update.revision = 2;
    update.bindings = Some(Vec::new());
    update_service_map(&db, &owner, &map.id, &update)
        .await
        .unwrap();
    delete_service_map(&db, &owner, &map.id, 3).await.unwrap();
}

#[tokio::test]
async fn listener_reservations_cover_other_owners_and_wildcards() {
    let (db, owner, other) = fixture().await;
    let input = input("first", 2222);
    insert_service_map(&db, &owner, &input).await.unwrap();
    let mut second = input.clone();
    second.definition.alias = "other".into();
    assert!(insert_service_map(&db, &other, &second).await.is_err());
    second.definition.listener =
        serde_json::from_value(json!({"mode":"tcp","bind":{"address":"0.0.0.0","port":2222}}))
            .unwrap();
    assert!(insert_service_map(&db, &other, &second).await.is_err());
    second.definition.listener =
        serde_json::from_value(json!({"mode":"udp","bind":{"address":"127.0.0.1","port":2222}}))
            .unwrap();
    insert_service_map(&db, &other, &second).await.unwrap();
}

#[tokio::test]
async fn explicit_guest_family_edits_reject_incompatible_bound_vms_atomically() {
    let (db, owner, _) = fixture().await;
    let target = vm(&db, &owner, "ipv4").await;
    let mut input = input("family", 2244);
    input.bindings.push(ServiceBinding {
        vm_id: target.id,
        route_id: input.definition.routes[0].id.clone(),
    });
    let map = insert_service_map(&db, &owner, &input).await.unwrap();
    input.definition.routes[0].guest_family = firemage_wire::GuestFamily::Ipv6;
    for bindings in [None, Some(input.bindings.clone())] {
        let update = ServiceMapUpdate {
            revision: 1,
            definition: input.definition.clone(),
            bindings,
        };
        assert!(
            update_service_map(&db, &owner, &map.id, &update)
                .await
                .is_err()
        );
        assert_eq!(service_map(&db, &owner, &map.id).await.unwrap().revision, 1);
    }
}

#[tokio::test]
async fn tls_secret_references_are_owner_scoped_and_protect_deletion() {
    let (db, owner, other) = fixture().await;
    let mut input = input("secure", 2222);
    input.definition.routes[0].backend=serde_json::from_value(json!({"mode":"tls","server_name":"guest.example.com","trust":{"mode":"ca","certificate":{"secret":"ca"}}})).unwrap();
    crate::put_secret(&db, &other, "ca", "opaque".into())
        .await
        .unwrap();
    assert!(insert_service_map(&db, &owner, &input).await.is_err());
    crate::put_secret(&db, &owner, "ca", "opaque".into())
        .await
        .unwrap();
    let map = insert_service_map(&db, &owner, &input).await.unwrap();
    assert!(
        crate::delete_secret(&db, &owner, "ca")
            .await
            .unwrap_err()
            .is::<crate::CatalogInUse>()
    );
    assert!(crate::delete_secret(&db, &other, "ca").await.unwrap());
    delete_service_map(&db, &owner, &map.id, 1).await.unwrap();
    assert!(crate::delete_secret(&db, &owner, "ca").await.unwrap());
}
