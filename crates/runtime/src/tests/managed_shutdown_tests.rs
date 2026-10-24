use super::*;
use firemage_guest_control_protocol::{Command, Request, Response, ShutdownCapabilities, Status};
use firemage_wire::VmShutdownPhase;
use std::sync::{Arc, Mutex, atomic::Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Copy)]
enum Guest {
    Current,
    LostReply,
    Unsupported,
    Old,
    RejectOnce,
    InvalidReply,
}

async fn managed(
    vm: &Fixture,
    mode: Guest,
) -> (tokio::task::JoinHandle<()>, Arc<Mutex<Vec<String>>>) {
    let pid = std::process::id() as i32;
    firemage_queries::set_process(
        &vm.runtime.db,
        &vm.id,
        pid,
        crate::process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    let row = firemage_queries::vm_by_id(&vm.runtime.db, &vm.id)
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
    vm.runtime.restore_guest_boot_snapshot(&vm.id, &json!({
        "version":1,"pid":row.pid,"process_start":row.process_start,"vsock":true,"control":true
    })).unwrap();
    let socket = vm.runtime.shell_socket(&row, &spec);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let recorded = commands.clone();
    let pending_path = vm.runtime.directory(&vm.id).join("shutdown-request.json");
    let server = tokio::spawn(async move {
        let mut rejected = false;
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut line = Vec::new();
            while !line.ends_with(b"\n") {
                line.push(stream.read_u8().await.unwrap());
                assert!(line.len() < 128);
            }
            assert_eq!(
                line,
                format!("CONNECT {}\n", firemage_guest_control_protocol::PORT).as_bytes()
            );
            stream.write_all(b"OK 1\n").await.unwrap();
            let len = stream.read_u32().await.unwrap() as usize;
            assert!(len < firemage_guest_control_protocol::MAX_FRAME_BYTES);
            let mut bytes = vec![0; len];
            stream.read_exact(&mut bytes).await.unwrap();
            let request: Request = firemage_guest_control_protocol::decode(&bytes).unwrap();
            request.ensure_valid().unwrap();
            let is_probe = matches!(request.command, Command::ShutdownCapabilities);
            assert!(is_probe || matches!(request.command, Command::Shutdown));
            recorded
                .lock()
                .unwrap()
                .push(if is_probe { "probe" } else { "shutdown" }.into());
            if is_probe && matches!(mode, Guest::Old) {
                // Older strict helpers close on unknown commands before executing anything.
                continue;
            }
            if !is_probe {
                let saved: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&pending_path).unwrap()).unwrap();
                assert_eq!(saved["operation"]["phase"], "unconfirmed");
                if matches!(mode, Guest::LostReply) {
                    continue;
                }
            }
            let rejection = !is_probe && matches!(mode, Guest::RejectOnce) && !rejected;
            rejected |= rejection;
            let response = Response {
                version: request.version,
                request_id: if !is_probe && matches!(mode, Guest::InvalidReply) {
                    "foreign-request".into()
                } else {
                    request.request_id
                },
                status: Status {
                    generation: 31,
                    ..Default::default()
                },
                error: rejection.then(|| "managed supervisor is not ready for shutdown".into()),
                usb: None,
                mount_capabilities: None,
                mount_progress: None,
                shutdown: is_probe.then_some(ShutdownCapabilities {
                    managed_supervisor: !matches!(mode, Guest::Unsupported),
                }),
            };
            let bytes = firemage_guest_control_protocol::encode(&response).unwrap();
            stream.write_u32(bytes.len() as u32).await.unwrap();
            stream.write_all(&bytes).await.unwrap();
        }
    });
    (server, commands)
}

#[tokio::test]
async fn managed_shutdown_signals_the_supervisor_without_a_keyboard_event_and_keeps_one_intent() {
    for mode in [Guest::Current, Guest::LostReply, Guest::InvalidReply] {
        let vm = fixture("running", "Running", false).await;
        let (server, commands) = managed(&vm, mode).await;
        let result = vm
            .runtime
            .action(&vm.owner, &vm.id, VmAction::Shutdown)
            .await;
        let expected = if matches!(mode, Guest::LostReply | Guest::InvalidReply) {
            assert!(result.unwrap_err().to_string().contains("unconfirmed"));
            VmShutdownPhase::Unconfirmed
        } else {
            assert_eq!(
                result.unwrap().shutdown_operation.unwrap().phase,
                VmShutdownPhase::Accepted
            );
            VmShutdownPhase::Accepted
        };
        let restarted = Runtime::new(vm.runtime.db.clone(), vm.runtime.config.clone());
        let repeated = restarted
            .action(&vm.owner, &vm.id, VmAction::Shutdown)
            .await
            .unwrap();
        assert_eq!(repeated.shutdown_operation.unwrap().phase, expected);
        assert_eq!(*commands.lock().unwrap(), ["probe", "shutdown"]);
        assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 0);
        server.abort();
    }
}

#[tokio::test]
async fn definite_shutdown_rejection_allows_retry_without_sending_a_keyboard_event() {
    let vm = fixture("running", "Running", false).await;
    let (server, commands) = managed(&vm, Guest::RejectOnce).await;
    let rejected = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap_err();
    assert!(rejected.to_string().contains("Guest shutdown rejected"));
    assert!(
        !vm.runtime
            .directory(&vm.id)
            .join("shutdown-request.json")
            .exists()
    );
    let accepted = vm
        .runtime
        .action(&vm.owner, &vm.id, VmAction::Shutdown)
        .await
        .unwrap();
    assert_eq!(
        accepted.shutdown_operation.unwrap().phase,
        VmShutdownPhase::Accepted
    );
    assert_eq!(
        *commands.lock().unwrap(),
        ["probe", "shutdown", "probe", "shutdown"]
    );
    assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 0);
    server.abort();
}

#[tokio::test]
async fn old_or_unmanaged_guest_helpers_fall_back_before_any_shutdown_mutation() {
    for mode in [Guest::Old, Guest::Unsupported] {
        let vm = fixture("running", "Running", false).await;
        let (server, commands) = managed(&vm, mode).await;
        let result = vm
            .runtime
            .action(&vm.owner, &vm.id, VmAction::Shutdown)
            .await
            .unwrap();
        assert_eq!(
            result.shutdown_operation.unwrap().phase,
            VmShutdownPhase::Accepted
        );
        assert_eq!(*commands.lock().unwrap(), ["probe"]);
        assert_eq!(vm.shutdown_calls.load(Ordering::SeqCst), 1);
        server.abort();
    }
}
