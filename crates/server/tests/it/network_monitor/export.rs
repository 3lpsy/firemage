use super::*;

#[tokio::test]
async fn export_streams_multiple_pages_without_history_counts() {
    let f = Fixture::new().await;
    let token = f.login("reader").await;
    let foreign = f.login("other").await;
    let owner = firemage_queries::user_by_name(&f.runtime.db, "reader")
        .await
        .unwrap()
        .unwrap();
    let vm = firemage_queries::insert_vm(
        &f.runtime.db,
        &owner.id,
        "export",
        json!({"name":"export", "kind":"persistent"}).to_string(),
        "/tmp/export.sock".into(),
    )
    .await
    .unwrap();
    let event = serde_json::from_value(json!({
        "id":0, "at":1000, "kind":"http", "verdict":"allowed", "bytes_in":5, "bytes_out":1,
    }))
    .unwrap();
    let event = firemage_queries::event_row(&owner.id, &vm.id, None, &event).unwrap();
    firemage_queries::insert_events(&f.runtime.db, vec![event; 1001])
        .await
        .unwrap();
    let base = format!("/v1/vms/{}/network/export", vm.id);
    let request = Request::builder()
        .uri(&base)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    f.statements.lock().unwrap().clear();
    let response = f.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "application/x-ndjson");
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let events: Vec<firemage_wire::NetworkEvent> = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 1001);
    assert!(events.windows(2).all(|pair| pair[0].id > pair[1].id));
    assert!(
        events
            .iter()
            .all(|event| (event.bytes_in, event.bytes_out) == (5, 1))
    );
    let statements = std::mem::take(&mut *f.statements.lock().unwrap());
    let history: Vec<_> = statements
        .iter()
        .filter(|sql| sql.contains("\"network_events\""))
        .collect();
    assert_eq!(history.len(), 2, "one history query per page: {history:?}");
    assert!(
        history
            .iter()
            .all(|sql| !sql.to_ascii_uppercase().contains("COUNT("))
    );

    let (status, _) = f.request("GET", &base, &foreign, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for query in ["limit=1001", "run=01234567-89ab-cdef-0123-456789abcdef"] {
        let (status, _) = f
            .request("GET", &format!("{base}?{query}"), &token, Value::Null)
            .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "invalid scope must fail before streaming"
        );
    }
}
