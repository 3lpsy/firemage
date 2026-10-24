use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::{io::Write, path::PathBuf};
use tower::ServiceExt;

async fn request(
    router: &Router,
    method: &str,
    path: &str,
    token: &str,
    body: Value,
    revision: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"));
    if let Some(revision) = revision {
        request = request.header("if-match", format!("\"{revision}\""));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// An admin, the VM's owner and a stranger (tokens named after them), plus `owner`'s stopped
/// `cached` VM with volume `cache` and the path its disk would take.
struct Fixture {
    _directory: tempfile::TempDir,
    router: Router,
    id: String,
    disk: PathBuf,
}

async fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut users = Vec::new();
    for (name, admin) in [("admin", true), ("owner", false), ("stranger", false)] {
        let user = firemage_queries::add_user(&db, name.into(), None, admin, None)
            .await
            .unwrap();
        firemage_queries::insert_credential(
            &db,
            &user.id,
            firemage_auth::token_hash(name),
            "session",
            "test",
            firemage_queries::now() + 600,
        )
        .await
        .unwrap();
        users.push(user.id);
    }
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let spec = json!({
        "name":"cached","kind":"persistent","web_terminal":{},
        "volumes":[{"name":"cache","size_mib":64,"guest_path":"/cache"}]
    });
    let vm = runtime
        .define(&users[1], serde_json::from_value(spec).unwrap())
        .await
        .unwrap();
    let disk = directory
        .path()
        .join("vms")
        .join(&vm.id)
        .join("volume-cache.ext4");
    std::fs::create_dir_all(disk.parent().unwrap()).unwrap();
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    Fixture {
        _directory: directory,
        router,
        id: vm.id,
        disk,
    }
}

#[tokio::test]
async fn volume_delete_is_admin_only_validated_and_recorded_and_rebuild_honors_if_match() {
    let Fixture {
        _directory,
        router,
        id,
        disk,
    } = fixture().await;
    std::fs::write(&disk, b"data").unwrap();
    let path = format!("/v1/vms/{id}/volumes");

    let (status, _) = request(
        &router,
        "DELETE",
        &format!("{path}/cache"),
        "owner",
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = request(
        &router,
        "DELETE",
        &format!("{path}/Cache"),
        "admin",
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(disk.exists());
    let (status, _) = request(
        &router,
        "DELETE",
        &format!("{path}/cache"),
        "admin",
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!disk.exists());
    let (_, activity) = request(&router, "GET", "/v1/activity", "admin", Value::Null, None).await;
    assert!(
        activity
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["action"] == "vm.volume.delete")
    );

    let actions = format!("/v1/vms/{id}/actions");
    let stale = "0".repeat(64);
    let (status, _) = request(
        &router,
        "POST",
        &actions,
        "admin",
        json!({"action":"rebuild"}),
        Some(&stale),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn volume_list_reports_disks_to_owners_and_admins() {
    let Fixture {
        _directory,
        router,
        id,
        disk,
    } = fixture().await;
    let path = format!("/v1/vms/{id}/volumes");
    let list = |token: &'static str| request(&router, "GET", &path, token, Value::Null, None);

    let (status, _) = list("stranger").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, volumes) = list("owner").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        volumes,
        json!([{"name":"cache","guest_path":"/cache","size_mib":64,"disk":null}])
    );

    // A sparse 64 MiB disk with 1 MiB written. Sync and close it: some filesystems (ZFS,
    // FUSE overlays) report blocks only after a sync or while no writer holds the file.
    {
        let mut file = std::fs::File::create(&disk).unwrap();
        file.write_all(&vec![0xa5; 1 << 20]).unwrap();
        file.set_len(64 << 20).unwrap();
        file.sync_all().unwrap();
    }
    for token in ["owner", "admin"] {
        let (status, volumes) = list(token).await;
        assert_eq!(status, StatusCode::OK, "{token}");
        let disk = &volumes[0]["disk"];
        assert_eq!(disk["capacity_bytes"], 64 << 20, "{token}");
        let allocated = disk["allocated_bytes"].as_u64().unwrap();
        assert!(
            0 < allocated && allocated < 64 << 20,
            "{token}: {allocated}"
        );
    }

    let (status, _) = request(
        &router,
        "DELETE",
        &format!("{path}/cache"),
        "admin",
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(list("owner").await.1[0]["disk"], Value::Null);
}
