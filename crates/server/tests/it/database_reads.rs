use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use firemage_wire::DatabaseJournal;
use sea_orm::TransactionTrait;
use std::time::Duration;
use tower::ServiceExt;

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

// An open write transaction stands in for a commit stalled on fsync during a guest build.
#[tokio::test]
async fn vm_list_answers_during_a_write_only_with_wal() {
    for journal in [DatabaseJournal::Wal, DatabaseJournal::Delete] {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}/firemage.db?mode=rwc",
            directory.path().display()
        );
        let store = firemage_queries::connect_store(&url, journal)
            .await
            .unwrap();
        let hash = firemage_auth::hash_password("test-password-123").unwrap();
        firemage_queries::add_user(&store.writer, "admin".into(), Some(hash), true, None)
            .await
            .unwrap();
        let config = firemage_config::Server {
            data_dir: Some(directory.path().into()),
            database: Some(url),
            database_journal: Some(journal),
            ..Default::default()
        };
        let runtime = firemage_runtime::Runtime::new(store.writer.clone(), config)
            .with_reads(store.reader.clone());
        let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
        let login = Request::post("/v1/auth/login")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"username":"admin","password":"test-password-123"}"#,
            ))
            .unwrap();
        let (status, session) = send(&router, login).await;
        assert_eq!(status, StatusCode::OK, "{session}");
        let token = session["token"].as_str().unwrap().to_owned();

        let write = store.writer.begin().await.unwrap();
        firemage_queries::add_user(&write, "pending".into(), None, false, None)
            .await
            .unwrap();
        let list = Request::get("/v1/vms")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let bound = match journal {
            DatabaseJournal::Wal => Duration::from_secs(10),
            DatabaseJournal::Delete => Duration::from_millis(300),
        };
        let listed = tokio::time::timeout(bound, send(&router, list)).await;
        match journal {
            DatabaseJournal::Wal => assert_eq!(listed.unwrap().0, StatusCode::OK),
            DatabaseJournal::Delete => assert!(listed.is_err(), "the read did not wait"),
        }
        write.commit().await.unwrap();
        let names: Vec<_> = firemage_queries::users(&store.reader)
            .await
            .unwrap()
            .into_iter()
            .map(|user| user.username)
            .collect();
        assert!(
            names.contains(&"pending".to_owned()),
            "{journal}: {names:?}"
        );
    }
}
