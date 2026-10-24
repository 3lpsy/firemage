use axum::{
    Json, Router,
    extract::{Request, State},
    response::IntoResponse,
};
use firemage_runtime::Runtime;
use firemage_wire::{VmAction, VmState};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Mutex;

// Keep concurrent Start calls from changing tracing callsite interest during log capture.
static START_TESTS: Mutex<()> = Mutex::const_new(());

#[derive(Clone)]
struct Fake {
    configured: bool,
    requests: Arc<Mutex<Vec<String>>>,
}
async fn handle(State(fake): State<Fake>, request: Request) -> impl IntoResponse {
    let route = format!("{} {}", request.method(), request.uri().path());
    fake.requests.lock().await.push(route.clone());
    Json(if route == "GET /" {
        json!({"state":"Not started"})
    } else if route == "GET /vm/config" {
        if fake.configured {
            json!({"boot-source":{"kernel_image_path":"/manual-kernel"},"drives":[{"is_root_device":true}]})
        } else {
            json!({"boot-source":null,"drives":[]})
        }
    } else {
        serde_json::Value::Null
    })
}

#[tokio::test]
async fn start_prepares_manually_launched_vm_and_preserves_already_configured_vm() {
    let _guard = START_TESTS.lock().await;
    for configured in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("api.sock");
        let fake = Fake {
            configured,
            requests: Arc::default(),
        };
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let app = Router::new().fallback(handle).with_state(fake.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let user = firemage_queries::add_user(&db, "admin".into(), None, true, None)
            .await
            .unwrap();
        let kernel_dir = dir.path().join("kernels");
        std::fs::create_dir(&kernel_dir).unwrap();
        std::fs::write(kernel_dir.join("kernel"), b"kernel").unwrap();
        let runtime = Runtime::new(
            db.clone(),
            firemage_config::Server {
                data_dir: Some(dir.path().into()),
                kernel_dir: Some(kernel_dir),
                allow_trusted_vms: Some(true),
                ..Default::default()
            },
        );
        let row = firemage_queries::insert_vm(&db,&user.id,"manual",json!({"name":"manual","kernel":{"kind":"kernel","name":"kernel"},"security":{"mode":"trusted"}}).to_string(),socket.to_str().unwrap().into()).await.unwrap();
        std::fs::create_dir_all(runtime.directory(&row.id)).unwrap();
        std::fs::write(runtime.directory(&row.id).join("rootfs.ext4"), b"root disk").unwrap();
        // The in-process API represents a launched VMM with a persisted process identity.
        let pid = std::process::id() as i32;
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let start = stat
            .rsplit_once(") ")
            .unwrap()
            .1
            .split_whitespace()
            .nth(19)
            .unwrap();
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        firemage_queries::set_process(&db, &row.id, pid, format!("{}:{start}", boot.trim()))
            .await
            .unwrap();
        let row = firemage_queries::vm(&db, &user.id, &row.id).await.unwrap();
        let row = firemage_queries::set_vm_state(&db, row, "ready", None, Some(pid))
            .await
            .unwrap();
        let vm = runtime
            .action(&user.id, &row.id, VmAction::start())
            .await
            .unwrap();
        assert_eq!(vm.state, VmState::Running);
        let requests = fake.requests.lock().await.clone();
        assert_eq!(requests.last().unwrap(), "PUT /actions");
        if configured {
            assert_eq!(requests, vec!["GET /", "GET /vm/config", "PUT /actions"]);
        } else {
            assert!(requests.contains(&"PUT /machine-config".into()));
            assert!(requests.contains(&"PUT /boot-source".into()));
            assert!(requests.contains(&"PUT /drives/rootfs".into()));
        }
        server.abort();
    }
}

#[tokio::test]
async fn failed_start_of_prepared_vm_stops_its_process_and_records_failure() {
    let _guard = START_TESTS.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let kernels = directory.path().join("kernels");
    std::fs::create_dir(&kernels).unwrap();
    std::fs::write(kernels.join("kernel"), b"kernel").unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            kernel_dir: Some(kernels),
            firecracker: Some("/usr/bin/python3".into()),
            firecracker_args: Some(vec![
                format!(
                    "{}/tests/fixtures/oneshot_vmm.py",
                    env!("CARGO_MANIFEST_DIR")
                ),
                "--reject-start".into(),
            ]),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let spec = serde_json::from_value(json!({"name":"prepared", "security":{"mode":"trusted"},
        "kernel":{"kind":"kernel","name":"kernel"}}))
    .unwrap();
    let vm = runtime.define(&user.id, spec).await.unwrap();
    std::fs::create_dir_all(runtime.directory(&vm.id)).unwrap();
    std::fs::write(runtime.directory(&vm.id).join("rootfs.ext4"), b"disk").unwrap();
    assert_eq!(
        runtime
            .action(&user.id, &vm.id, VmAction::Prepare)
            .await
            .unwrap()
            .state,
        VmState::Ready
    );
    let prepared = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let pid = prepared.pid.unwrap();
    // CORE-066: the failure reaches the log at warn with the VM id and the cause.
    let (guard, captured) = firemage_logging::capture(tracing::Level::INFO);
    let error = runtime
        .action(&user.id, &vm.id, VmAction::start())
        .await
        .unwrap_err();
    drop(guard);
    let text = captured.text();
    let warning = text
        .lines()
        .find(|line| line.contains("vm action failed"))
        .unwrap_or_else(|| panic!("no failure line: {text}"));
    for expected in [" WARN ", vm.id.as_str(), "fixture rejected start"] {
        assert!(warning.contains(expected), "{expected}: {text}");
    }
    assert!(text.contains("to=\"failed\""), "{text}");
    assert!(
        error.to_string().contains("fixture rejected start"),
        "{error}"
    );
    let failed = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    assert_eq!(failed.state, "failed");
    assert!(failed.pid.is_none());
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
}
