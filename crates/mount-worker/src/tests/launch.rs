use super::{Command, WorkerHandle, control, worker};
use std::{
    os::unix::net::UnixDatagram,
    time::{Duration, Instant},
};

#[test]
fn cancelled_initialization_reaps_its_unpublished_child() {
    let (socket, peer) = UnixDatagram::pair().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let (process, relay) = worker("30");
    let child = crate::WorkerCancellation::for_process(process.id()).unwrap();
    let mut handle = WorkerHandle {
        socket,
        process,
        relay,
        exit: None,
        writer: None,
        source_lock: None,
        launch_aliases: None,
        client_socket: None,
        operation_timeout: Duration::from_secs(600),
    };
    let control = crate::LaunchControl::new(Instant::now() + Duration::from_secs(90));
    let cancellation = control.clone();
    let task = std::thread::spawn(move || {
        let result = handle.request(Command::Initialize {
                pending_ignores: Vec::new(),            definition: Box::new(serde_json::from_value(serde_json::json!({"name":"cancel", "source":{"kind":"remote", "endpoint_id":"source"}})).unwrap()),
            local_root: None,
            audit_seconds: 300,
        }, None, control.deadline(), Some(&control));
        drop(handle);
        result
    });
    let (command, _): (Command, _) = control::receive(&peer).unwrap();
    assert!(matches!(command, Command::Initialize { .. }));
    let started = Instant::now();
    cancellation.cancel();
    assert!(
        task.join()
            .unwrap()
            .err()
            .unwrap()
            .to_string()
            .contains("construction cancelled")
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(child.is_exited().unwrap());
}
