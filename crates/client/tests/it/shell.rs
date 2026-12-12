use axum::{
    Json, Router,
    extract::{Path, State, ws::Message, ws::WebSocketUpgrade},
    http::HeaderMap,
    response::Response,
    routing::{get, post},
};
use firemage_client::{Client, ShellEvent};
use firemage_outbound::{ClientPolicy, NoSecrets};
use firemage_wire::{ShellAttachRequest, WebShellSession};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

const TICKET: &str = "fm_shell_0000000000000000000000000000000000000000000000000000000000000000";
const GOOD: &str = "00000000-0000-4000-8000-000000000001";

// The fake server reports what it saw here; the test body does the asserting.
type Seen = UnboundedSender<String>;

fn header(headers: &HeaderMap, name: &str) -> String {
    let value = headers.get(name).and_then(|value| value.to_str().ok());
    format!("{name}: {}", value.unwrap_or("<missing>"))
}

async fn session(
    State(seen): State<Seen>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Json<WebShellSession> {
    let _ = seen.send(format!("post {}", header(&headers, "authorization")));
    // Any other VM gets a URL the client must refuse.
    let vm = if id == GOOD { id } else { GOOD.into() };
    Json(WebShellSession {
        url: format!("/v1/vms/{vm}/shell/ws"),
        ticket: TICKET.into(),
    })
}

// Pings, outlives the client's 1 s request timeout, then streams output and an exit status.
async fn connect(State(seen): State<Seen>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    for name in ["authorization", "sec-websocket-protocol"] {
        let _ = seen.send(format!("upgrade {}", header(&headers, name)));
    }
    ws.protocols(["firemage-shell"])
        .on_upgrade(move |mut socket| async move {
            let text = |value: serde_json::Value| Message::Text(value.to_string().into());
            let _ = socket.send(text(serde_json::json!({"type":"ready"}))).await;
            let _ = socket.send(Message::Ping(b"alive".to_vec().into())).await;
            // Waits for the pong and the client's resize, which may come in either order.
            let frames = async {
                let (mut is_pong, mut is_resize) = (false, false);
                while let Some(Ok(frame)) = socket.recv().await {
                    is_pong |= matches!(&frame, Message::Pong(bytes) if bytes.as_ref() == b"alive");
                    is_resize |= matches!(&frame, Message::Text(text) if text.contains("resize"));
                    let _ = seen.send(format!("frame {frame:?}"));
                    if is_pong && is_resize {
                        return true;
                    }
                }
                false
            };
            if !tokio::time::timeout(Duration::from_secs(5), frames)
                .await
                .unwrap_or(false)
            {
                let _ = seen.send("no pong".into());
                return;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
            let output = serde_json::json!({"type":"output","data":"aGk="});
            let _ = socket.send(text(output)).await;
            let exit = serde_json::json!({"type":"exit","code":null,"signal":15});
            let _ = socket.send(text(exit)).await;
        })
}

#[tokio::test]
async fn shell_channel_outlives_request_timeout_and_answers_pings() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (seen, mut observed) = unbounded_channel();
    let router = Router::new()
        .route("/v1/vms/{id}/shell/sessions", post(session))
        .route("/v1/vms/{id}/shell/ws", get(connect))
        .with_state(seen);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let policy = ClientPolicy {
        timeout: Duration::from_secs(1),
        ..Default::default()
    };
    let client = Client::with_policy(
        &base,
        None,
        Some("fixture-token".into()),
        None,
        &policy,
        &NoSecrets,
    )
    .await
    .unwrap();
    let request = ShellAttachRequest::default();
    let error = client.shell_channel("web", &request).await.err().unwrap();
    assert!(error.to_string().contains("invalid VM ID"), "{error}");
    let other = "00000000-0000-4000-8000-000000000002";
    let error = client.shell_channel(other, &request).await.err().unwrap();
    assert!(
        error.to_string().contains("unexpected shell URL"),
        "{error}"
    );
    let mut channel = client.shell_channel(GOOD, &request).await.unwrap();
    channel.resize(30, 100).unwrap();
    let events = tokio::time::timeout(Duration::from_secs(10), async {
        let mut events = Vec::new();
        loop {
            let event = channel.next().await.unwrap().unwrap();
            let done = matches!(event, ShellEvent::Exit { .. });
            events.push(event);
            if done {
                return events;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            ShellEvent::Output(b"hi".to_vec()),
            ShellEvent::Exit {
                code: None,
                signal: Some(15)
            }
        ]
    );
    let mut seen = Vec::new();
    while let Ok(entry) = observed.try_recv() {
        seen.push(entry);
    }
    let bearer = "authorization: Bearer fixture-token";
    let protocol = format!("upgrade sec-websocket-protocol: firemage-shell, {TICKET}");
    assert_eq!(
        seen[..2],
        [format!("post {bearer}"), format!("post {bearer}")]
    );
    assert_eq!(seen[2..4], [format!("upgrade {bearer}"), protocol]);
    // The writer task sends the resize while the reader answers the ping, in either order.
    let is_resize = |entry: &String| entry.starts_with("frame Text") && entry.contains("resize");
    assert!(seen[4..].iter().any(is_resize), "{seen:?}");
    assert!(
        seen[4..]
            .iter()
            .any(|entry| entry.starts_with("frame Pong")),
        "{seen:?}"
    );
    assert_eq!(seen.len(), 6, "{seen:?}");
}
