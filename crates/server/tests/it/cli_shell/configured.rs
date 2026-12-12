use super::{exercise, fixture_with, flow};
use firemage_client::{Client, DetachReason, ShellEvent};
use firemage_guest_protocol::ClientMessage;
use firemage_wire::ShellAttachRequest;
use serde_json::json;

// The spec decides what a configured session and a plain shell run, and as whom.
#[tokio::test]
async fn configured_sessions_and_the_default_user_reach_the_guest() {
    let terminal = json!({"command": ["/bin/sh", "-i"], "user": "agent",
        "sessions": {"claude": {"command": ["/usr/local/bin/claude"]}}});
    let fixture = fixture_with(json!({"web_terminal": terminal})).await;
    let client = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    let claude = ShellAttachRequest {
        session: Some("claude".into()),
        ..Default::default()
    };
    let mut channel = client.shell_channel(&fixture.vm, &claude).await.unwrap();
    channel.detach().await.unwrap();
    let detached = ShellEvent::Detached(DetachReason::Requested);
    assert_eq!(channel.next().await.unwrap(), Some(detached));
    exercise(&client, &fixture.vm, &ShellAttachRequest::default()).await;
    let attach = |session: Option<&str>, command: &[&str]| ClientMessage::Attach {
        version: 2,
        session: session.map(Into::into),
        command: command.iter().map(|word| (*word).to_owned()).collect(),
        user: Some("agent".into()),
        cwd: None,
        rows: 24,
        cols: 80,
    };
    assert_eq!(
        fixture.frames.lock().unwrap()[..2],
        [
            attach(Some("claude"), &["/usr/local/bin/claude"]),
            attach(None, &["/bin/sh", "-i"]),
        ]
    );
    // Overrides of a configured session are refused before the upgrade.
    let root = ShellAttachRequest {
        user: Some("root".into()),
        ..claude
    };
    let error = client.shell_channel(&fixture.vm, &root).await.err();
    let error = error.unwrap().to_string();
    assert!(
        error.contains("400") && error.contains("--session claude"),
        "{error}"
    );
    // A browser that predates sessions still reads an ephemeral attach as `ready`.
    let mut socket = flow::connect(&fixture).await;
    assert_eq!(flow::receive(&mut socket).await["type"], "flow-control");
    assert_eq!(flow::receive(&mut socket).await, json!({"type": "ready"}));
}
