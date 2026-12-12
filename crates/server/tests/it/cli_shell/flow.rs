use super::{Fixture, ORIGIN, fixture_with, write};
use firemage_guest_protocol::ServerMessage;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, protocol::Role},
};

const CHUNK: usize = 16_384;
const FLOOD: usize = 4 * 1024 * 1024;
type Socket = WebSocketStream<reqwest::Upgraded>;

// The guest does not read input while writing, so a paste fills its socket during the flood.
pub(super) async fn flood(stream: &mut tokio::net::UnixStream) {
    let data = firemage_guest_protocol::encode_data(&vec![b'x'; CHUNK]);
    for _ in 0..FLOOD / CHUNK {
        write(stream, &ServerMessage::Output { data: data.clone() }).await;
    }
    write(
        stream,
        &ServerMessage::Exit {
            code: Some(9),
            signal: None,
        },
    )
    .await;
}

pub(super) async fn connect(fixture: &Fixture) -> Socket {
    let http = reqwest::Client::new();
    let cookie = format!("__Host-firemage_session={}", fixture.session);
    let csrf = firemage_auth::token_hash(&format!("firemage-browser-csrf:{}", fixture.session));
    let ticket: firemage_wire::WebShellSession = http
        .post(format!(
            "{}/v1/vms/{}/shell/sessions",
            fixture.base, fixture.vm
        ))
        .header("cookie", &cookie)
        .header("origin", ORIGIN)
        .header("x-csrf-token", csrf)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let response = http
        .get(format!("{}{}", fixture.base, ticket.url))
        .header("cookie", cookie)
        .header("origin", ORIGIN)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header(
            "sec-websocket-protocol",
            format!("firemage-shell-v2, {}", ticket.ticket),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(
        response.headers()["sec-websocket-protocol"],
        "firemage-shell-v2"
    );
    WebSocketStream::from_raw_socket(response.upgrade().await.unwrap(), Role::Client, None).await
}

pub(super) async fn receive(socket: &mut Socket) -> Value {
    loop {
        match socket.next().await.unwrap().unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(bytes) => socket.send(Message::Pong(bytes)).await.unwrap(),
            Message::Pong(_) => {}
            frame => panic!("unexpected {frame:?}"),
        }
    }
}

async fn send(socket: &mut Socket, frame: Value) {
    socket
        .send(Message::Text(frame.to_string().into()))
        .await
        .unwrap();
}

#[tokio::test]
async fn browser_output_waits_for_rendering_and_acks_pass_a_stalled_paste() {
    let fixture = fixture_with(json!({"web_terminal": {"command": ["/flood"]}})).await;
    let mut socket = connect(&fixture).await;
    let greeting = receive(&mut socket).await;
    assert_eq!(
        greeting,
        json!({"type": "flow-control", "input_frames": 8, "output_bytes": 65536})
    );
    assert_eq!(receive(&mut socket).await, json!({"type": "ready"}));
    let mut output = 0;
    while output < 65536 {
        let frame = receive(&mut socket).await;
        assert_eq!(frame["type"], "output");
        output += firemage_guest_protocol::decode_data(frame["data"].as_str().unwrap())
            .unwrap()
            .len();
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(100), receive(&mut socket))
            .await
            .is_err()
    );
    send(&mut socket, json!({"type": "output-ack", "bytes": output})).await;
    let mut credits = 8;
    let mut pasted = 0;
    let input = firemage_guest_protocol::encode_data(&vec![b'p'; CHUNK]);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            while credits > 0 && pasted < 1024 * 1024 {
                send(&mut socket, json!({"type": "input", "data": input})).await;
                credits -= 1;
                pasted += CHUNK;
            }
            let frame = receive(&mut socket).await;
            match frame["type"].as_str().unwrap() {
                "input-ack" => credits += frame["frames"].as_u64().unwrap(),
                "output" => {
                    let bytes =
                        firemage_guest_protocol::decode_data(frame["data"].as_str().unwrap())
                            .unwrap()
                            .len();
                    output += bytes;
                    send(&mut socket, json!({"type": "output-ack", "bytes": bytes})).await;
                }
                "exit" => {
                    assert_eq!(frame["code"], 9);
                    break;
                }
                _ => panic!("unexpected {frame:?}"),
            }
        }
    })
    .await
    .expect("render acknowledgments stalled behind input");
    assert_eq!(output, FLOOD);
    assert!(pasted >= 8 * CHUNK);
}
