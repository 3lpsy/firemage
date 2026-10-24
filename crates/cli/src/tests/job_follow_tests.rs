use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};

pub const RUN: &str = "00000000-0000-4000-8000-000000000001";
pub fn vm() -> Value {
    json!({"id":"vm", "owner_id":"owner", "spec":{"name":"job","kind":"job"},
           "state":"running","error":null,"started_run_id":RUN})
}
pub fn run(state: &str) -> Value {
    json!({"id":RUN,"vm_id":"vm","number":1,"state":state,"exit_code":7,
        "error":null,"started_at":1,"finished_at":2,"overrides":null,"disk_bytes":0})
}
pub fn server(
    steps: Vec<(String, Value)>,
) -> (firemage_client::Client, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = firemage_client::Client::new(
        &format!("http://{}", listener.local_addr().unwrap()),
        None,
        None,
    )
    .unwrap();
    let task = std::thread::spawn(move || {
        for (expected, response) in steps {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
                assert!(request.len() < 16384);
            }
            let header = String::from_utf8(request).unwrap();
            assert_eq!(
                header
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap(),
                expected
            );
            let length = header
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            let body = response.to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (client, task)
}

#[test]
fn missing_started_run_is_rejected_instead_of_guessing_latest() {
    let mut value = vm();
    value.as_object_mut().unwrap().remove("started_run_id");
    let vm = serde_json::from_value(value).unwrap();
    assert!(
        super::started_run(&vm)
            .unwrap_err()
            .to_string()
            .contains("did not identify")
    );
    assert!(
        matches!(super::stop_action(Some(RUN)), firemage_wire::VmAction::StopRun { run_id } if run_id == RUN)
    );
}
