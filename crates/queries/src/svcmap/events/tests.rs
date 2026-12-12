use super::*;
use firemage_wire::{ServiceMapCreate, ServiceMapUpdate, ServiceMonitoring};
use serde_json::json;

#[tokio::test]
async fn disabling_capture_closes_existing_rows_without_recording_new_connections() {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let input:ServiceMapCreate=serde_json::from_value(json!({"definition":{
        "alias":"shell","monitoring":"metadata","listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":2222}},
        "routes":[{"name":"ssh","guest_port":22}]
    }})).unwrap();
    let map = crate::insert_service_map(&db, &owner, &input)
        .await
        .unwrap();
    let mut event = ServiceEvent {
        id: 0,
        service_map_id: map.id.clone(),
        route_id: None,
        vm_id: None,
        run_id: None,
        connection_id: uuid::Uuid::new_v4().to_string(),
        generation: 1,
        protocol: "tcp".into(),
        state: "open".into(),
        started_at_ms: 1,
        updated_at_ms: 2,
        bytes_in: 7,
        bytes_out: 11,
        client_address: None,
        hostname: None,
        method: None,
        path: None,
        status: None,
        termination: None,
    };
    write_service_event(&db, &owner, &event).await.unwrap();
    let mut definition = input.definition;
    definition.monitoring = ServiceMonitoring::Off;
    crate::update_service_map(
        &db,
        &owner,
        &map.id,
        &ServiceMapUpdate {
            revision: 1,
            definition,
            bindings: None,
        },
    )
    .await
    .unwrap();
    event.state = "interrupted".into();
    event.updated_at_ms = 3;
    event.termination = Some("cancelled".into());
    write_service_event(&db, &owner, &event).await.unwrap();
    event.connection_id = uuid::Uuid::new_v4().to_string();
    write_service_event(&db, &owner, &event).await.unwrap();
    let rows = service_events(&db, &owner, Some(&map.id), &Default::default())
        .await
        .unwrap();
    assert_eq!(rows.events.len(), 1);
    assert_eq!(rows.events[0].state, "interrupted");
    assert_eq!(rows.events[0].bytes_out, 11);
    assert_eq!(clear_service_events(&db, &owner, &map.id).await.unwrap(), 1);
}
