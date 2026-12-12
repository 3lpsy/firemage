use super::{ORIGIN, fixture_with};
use firemage_client::{Client, DetachReason, ShellEvent};
use firemage_guest_protocol::ClientMessage;
use firemage_wire::{ShellAttachRequest, ShellSessionDefinition};
use serde_json::json;

fn work() -> ShellSessionDefinition {
    ShellSessionDefinition {
        name: "work".into(),
        command: vec!["/usr/local/bin/claude".into(), "--resume".into()],
        user: None,
        cwd: Some("/work/api".into()),
    }
}

// An added session reaches the guest with its own argv and cwd, and deletes with a guest kill.
#[tokio::test]
async fn added_sessions_launch_their_definition_and_delete_with_a_kill() {
    let terminal = json!({"command": ["/bin/sh", "-i"], "user": "agent",
        "sessions": {"claude": {"command": ["/usr/local/bin/claude"], "cwd": "/work"}}});
    let fixture = fixture_with(json!({"web_terminal": terminal})).await;
    let client = Client::new(&fixture.base, None, Some(fixture.api.clone())).unwrap();
    client
        .add_shell_session(&fixture.vm, &work())
        .await
        .unwrap();
    assert_eq!(
        client.added_shell_sessions(&fixture.vm).await.unwrap(),
        [work()]
    );
    let duplicate = client
        .add_shell_session(&fixture.vm, &work())
        .await
        .unwrap_err();
    assert!(duplicate.to_string().contains("409"), "{duplicate}");
    let request = ShellAttachRequest {
        session: Some("work".into()),
        ..Default::default()
    };
    let mut channel = client.shell_channel(&fixture.vm, &request).await.unwrap();
    channel.detach().await.unwrap();
    let detached = ShellEvent::Detached(DetachReason::Requested);
    assert_eq!(channel.next().await.unwrap(), Some(detached));
    let expected = ClientMessage::Attach {
        version: 2,
        session: Some("work".into()),
        command: work().command,
        user: Some("agent".into()),
        cwd: Some("/work/api".into()),
        rows: 24,
        cols: 80,
    };
    assert_eq!(fixture.frames.lock().unwrap()[0], expected);
    let overridden = ShellAttachRequest {
        command: Some(vec!["/bin/sh".into()]),
        ..request
    };
    let error = client.shell_channel(&fixture.vm, &overridden).await.err();
    assert!(error.unwrap().to_string().contains("400"));
    // Configured sessions belong to the VM definition.
    let configured = client
        .delete_shell_session(&fixture.vm, "claude")
        .await
        .unwrap_err();
    assert!(configured.to_string().contains("409"), "{configured}");
    client
        .delete_shell_session(&fixture.vm, "work")
        .await
        .unwrap();
    let killed = fixture.frames.lock().unwrap().last().cloned();
    assert!(matches!(killed, Some(ClientMessage::Kill { session, .. }) if session == "work"));
    assert!(
        client
            .added_shell_sessions(&fixture.vm)
            .await
            .unwrap()
            .is_empty()
    );
    let missing = client
        .delete_shell_session(&fixture.vm, "work")
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("404"), "{missing}");
    // Adds and deletes are recorded by name; argv, user and cwd stay out.
    let activity = firemage_queries::activity(&fixture.db, None).await.unwrap();
    for action in ["vm.shell.add", "vm.shell.delete"] {
        let rows: Vec<_> = activity.iter().filter(|row| row.action == action).collect();
        assert_eq!(rows.len(), 1, "{action}");
        assert_eq!(rows[0].resource, format!("{}/work", fixture.vm));
    }
}

// Browsers add sessions like they edit the VM: admin, same origin, CSRF and a JSON body.
#[tokio::test]
async fn browser_adds_need_admin_csrf_and_a_valid_json_definition() {
    let fixture = fixture_with(json!({})).await;
    let member = firemage_queries::add_user(&fixture.db, "member".into(), None, false, None)
        .await
        .unwrap();
    let member_token = firemage_auth::new_token("session");
    let hash = firemage_auth::token_hash(&member_token);
    let expires = firemage_queries::now() + 3600;
    firemage_queries::insert_credential(&fixture.db, &member.id, hash, "session", "t", expires)
        .await
        .unwrap();
    let http = reqwest::Client::new();
    let url = format!(
        "{}/v1/vms/{}/shell/added-sessions",
        fixture.base, fixture.vm
    );
    let post = |token: &str, csrf: bool, origin: &str, body: String| {
        let mut request = http
            .post(&url)
            .header("cookie", format!("__Host-firemage_session={token}"))
            .header("origin", origin)
            .header("content-type", "application/json")
            .body(body);
        if csrf {
            let csrf = format!("firemage-browser-csrf:{token}");
            request = request.header("x-csrf-token", firemage_auth::token_hash(&csrf));
        }
        async move { request.send().await.unwrap().status().as_u16() }
    };
    let body = serde_json::to_string(&work()).unwrap();
    let session = fixture.session.as_str();
    assert_eq!(post(session, false, ORIGIN, body.clone()).await, 403);
    assert_eq!(
        post(session, true, "https://evil.example", body.clone()).await,
        403
    );
    assert_eq!(post(&member_token, true, ORIGIN, body.clone()).await, 403);
    let relative = json!({"name": "rel", "command": ["claude"]}).to_string();
    assert_eq!(post(session, true, ORIGIN, relative).await, 400);
    let unknown = json!({"name": "x", "command": ["/bin/sh"], "pwd": "/"}).to_string();
    assert_eq!(post(session, true, ORIGIN, unknown).await, 422);
    assert_eq!(post(session, true, ORIGIN, body).await, 201);
    let form = http
        .post(&url)
        .header("authorization", format!("Bearer {}", fixture.api))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("name=x")
        .send()
        .await
        .unwrap();
    assert_eq!(form.status().as_u16(), 415);
    let anonymous = http.get(&url).send().await.unwrap();
    assert_eq!(anonymous.status().as_u16(), 401);
}
