use super::{
    opening::{OLD_GUEST, Readiness, opening},
    relay_io::validate_input,
    tickets::{ShellState, Ticket},
    transport::Transport,
};
use firemage_guest_protocol::{ClientMessage, DetachReason, ServerMessage};
use firemage_wire::ShellAttachRequest;
use std::time::{Duration, Instant};

#[test]
fn tickets_are_single_use_and_expire() {
    let state = ShellState::default();
    let ticket = |created| Ticket {
        owner: "owner".into(),
        credential: "session".into(),
        vm: "vm".into(),
        transport: Transport::Browser,
        request: ShellAttachRequest::default(),
        created,
    };
    let binding = ticket(Instant::now());
    let browser = Transport::Browser;
    assert!(binding.is_bound_to("owner", "session", "vm", browser));
    assert!(!binding.is_bound_to("owner", "session", "vm", Transport::Bearer));
    assert!(!binding.is_bound_to("owner", "another-session", "vm", browser));
    assert!(!binding.is_bound_to("another-owner", "session", "vm", browser));
    assert!(!binding.is_bound_to("owner", "session", "another-vm", browser));
    let token = state.insert(binding).unwrap();
    assert_eq!(state.take(&token).unwrap().credential, "session");
    assert!(state.take(&token).is_none());
    let token = state
        .insert(ticket(Instant::now() - Duration::from_secs(31)))
        .unwrap();
    assert!(state.take(&token).is_none());
    assert!(state.take("invalid").is_none());
}
#[test]
fn clients_cannot_open_sessions_or_send_unbounded_input() {
    assert!(
        validate_input(
            &ClientMessage::Open {
                version: 1,
                command: vec!["/bin/sh".into()],
                rows: 24,
                cols: 80
            },
            true
        )
        .is_err()
    );
    assert!(
        validate_input(
            &ClientMessage::Attach {
                version: 2,
                session: None,
                command: vec!["/bin/sh".into()],
                user: Some("root".into()),
                cwd: None,
                rows: 24,
                cols: 80
            },
            true
        )
        .is_err()
    );
    assert!(validate_input(&ClientMessage::Resize { rows: 0, cols: 80 }, false).is_err());
    assert!(
        validate_input(
            &ClientMessage::Input {
                data: "not base64".into()
            },
            false
        )
        .is_err()
    );
    assert!(
        validate_input(
            &ClientMessage::Input {
                data: firemage_guest_protocol::encode_data(b"hello\n")
            },
            false
        )
        .is_ok()
    );
    assert!(
        validate_input(
            &ClientMessage::Resize {
                rows: 40,
                cols: 120
            },
            false
        )
        .is_ok()
    );
    // S7: detaching is only defined for named sessions; session requests never ride a shell.
    assert!(validate_input(&ClientMessage::Detach, false).is_err());
    assert!(validate_input(&ClientMessage::Detach, true).is_ok());
    let list = ClientMessage::List { version: 2 };
    assert!(validate_input(&list, true).is_err());
}

#[tokio::test]
async fn creation_requires_browser_admin_csrf_ownership_and_enabled_running_vm() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let stranger = firemage_queries::add_user(&db, "stranger".into(), None, true, None)
        .await
        .unwrap();
    let viewer = firemage_queries::add_user(&db, "viewer".into(), None, false, None)
        .await
        .unwrap();
    let config = firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        ..Default::default()
    };
    let app = crate::App::new(firemage_runtime::Runtime::new(db.clone(), config)).unwrap();
    let spec: firemage_wire::VmSpec =
        serde_json::from_value(serde_json::json!({"name":"test", "web_terminal":{}})).unwrap();
    let vm = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "test",
        serde_json::to_string(&spec).unwrap(),
        "/tmp/absent-shell-api.sock".into(),
    )
    .await
    .unwrap();
    let token = firemage_auth::new_token("session");
    // Session storage is exercised directly so these checks do not depend on password login.
    firemage_queries::insert_credential(
        &db,
        &owner.id,
        firemage_auth::token_hash(&token),
        "session",
        "test",
        firemage_queries::now() + 3600,
    )
    .await
    .unwrap();
    let router = crate::router(app);
    let uri = format!("/v1/vms/{}/shell/sessions", vm.id);
    let request = |token: Option<&str>, csrf: bool| {
        let mut builder = Request::builder()
            .method("POST")
            .uri(&uri)
            .header("origin", "https://console.example.test");
        if let Some(token) = token {
            builder = builder.header("cookie", format!("__Host-firemage_session={token}"));
            if csrf {
                builder = builder.header(
                    "x-csrf-token",
                    firemage_auth::token_hash(&format!("firemage-browser-csrf:{token}")),
                );
            }
        }
        builder.body(Body::empty()).unwrap()
    };
    assert_eq!(
        router
            .clone()
            .oneshot(request(None, false))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        router
            .clone()
            .oneshot(request(Some(&token), false))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let response = router
        .clone()
        .oneshot(request(Some(&token), true))
        .await
        .unwrap();
    assert!(!response.status().is_success());
    assert!(
        String::from_utf8(to_bytes(response.into_body(), 4096).await.unwrap().to_vec())
            .unwrap()
            .contains("running VM")
    );
    let vm = firemage_queries::set_vm_state(&db, vm, "running", None, None)
        .await
        .unwrap();
    assert_eq!(
        router
            .clone()
            .oneshot(request(Some(&token), true))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    for user in [stranger, viewer] {
        let token = firemage_auth::new_token("session");
        firemage_queries::insert_credential(
            &db,
            &user.id,
            firemage_auth::token_hash(&token),
            "session",
            "test",
            firemage_queries::now() + 3600,
        )
        .await
        .unwrap();
        assert_eq!(
            router
                .clone()
                .oneshot(request(Some(&token), true))
                .await
                .unwrap()
                .status()
                .is_success(),
            user.admin
        );
    }
    let mut disabled = spec;
    disabled.web_terminal = None;
    firemage_queries::update_vm_spec(
        &db,
        vm,
        "test".into(),
        serde_json::to_string(&disabled).unwrap(),
    )
    .await
    .unwrap();
    let response = router.oneshot(request(Some(&token), true)).await.unwrap();
    assert!(!response.status().is_success());
}

#[test]
fn ticket_protocol_header_is_unambiguous_and_bounded() {
    let token = firemage_auth::new_token("shell");
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        "sec-websocket-protocol",
        format!("firemage-shell, {token}").parse().unwrap(),
    );
    assert_eq!(
        super::routes::protocol_ticket(&headers).unwrap_or_else(|error| panic!("{}", error.1)),
        token
    );
    headers.insert(
        "sec-websocket-protocol",
        format!("firemage-shell-v2, {token}").parse().unwrap(),
    );
    assert_eq!(
        super::routes::protocol_ticket(&headers).unwrap_or_else(|error| panic!("{}", error.1)),
        token
    );
    for value in [
        format!("firemage-shell, {token}, extra"),
        format!("{token}, firemage-shell"),
        "firemage-shell, invalid".into(),
    ] {
        headers.insert("sec-websocket-protocol", value.parse().unwrap());
        assert!(super::routes::protocol_ticket(&headers).is_err());
    }
}

#[test]
fn browser_flow_control_bounds_both_directions_without_blocking_output_acks() {
    use super::flow::Flow;
    let mut flow = Flow::new(true);
    let output = ServerMessage::Output {
        data: firemage_guest_protocol::encode_data(&vec![0; 16_384]),
    };
    for _ in 0..4 {
        flow.output(&output).unwrap();
    }
    assert!(!flow.is_output_ready());
    assert!(flow.output(&output).is_err());
    for _ in 0..8 {
        assert!(
            flow.receive(r#"{"type":"input","data":"AA=="}"#)
                .unwrap()
                .is_some()
        );
    }
    assert!(flow.receive(r#"{"type":"input","data":"AA=="}"#).is_err());
    assert!(
        flow.receive(r#"{"type":"output-ack","bytes":16384}"#)
            .unwrap()
            .is_none()
    );
    assert!(flow.is_output_ready());
    for bytes in [0, 65_537] {
        assert!(
            flow.receive(&format!(r#"{{"type":"output-ack","bytes":{bytes}}}"#))
                .is_err()
        );
    }
    flow.completed();
    assert!(
        flow.receive(r#"{"type":"resize","rows":24,"cols":80}"#)
            .unwrap()
            .is_some()
    );
    let mut legacy = Flow::new(false);
    assert!(legacy.greeting().is_none());
    for _ in 0..16 {
        legacy.output(&output).unwrap();
    }
    assert!(legacy.is_output_ready());
    assert!(
        legacy
            .receive(r#"{"type":"output-ack","bytes":1}"#)
            .is_err()
    );
}

fn terminal(user: Option<&str>) -> firemage_wire::WebTerminal {
    firemage_wire::WebTerminal {
        command: vec!["/bin/bash".to_string(), "-l".into()],
        user: user.map(Into::into),
        ..Default::default()
    }
}

fn open(terminal: &firemage_wire::WebTerminal, request: &ShellAttachRequest) -> ClientMessage {
    opening(request, terminal.launch(request, &[]).unwrap())
}

#[test]
fn opening_keeps_v1_unless_the_launch_needs_attach() {
    let spec = terminal(None);
    assert_eq!(
        open(&spec, &ShellAttachRequest::default()),
        ClientMessage::Open {
            version: 1,
            command: spec.command.clone(),
            rows: 24,
            cols: 80
        }
    );
    let request = ShellAttachRequest {
        command: Some(vec!["id".into()]),
        user: Some("nobody".into()),
        session: Some("work".into()),
        rows: Some(40),
        cols: Some(120),
        main: false,
    };
    assert_eq!(
        open(&spec, &request),
        ClientMessage::Attach {
            version: 2,
            session: Some("work".into()),
            command: vec!["id".into()],
            user: Some("nobody".into()),
            cwd: None,
            rows: 40,
            cols: 120
        }
    );
    // A default user needs `Attach`, even for a plain ephemeral shell.
    assert_eq!(
        open(&terminal(Some("agent")), &ShellAttachRequest::default()),
        ClientMessage::Attach {
            version: 2,
            session: None,
            command: spec.command,
            user: Some("agent".into()),
            cwd: None,
            rows: 24,
            cols: 80
        }
    );
}

#[test]
fn main_opens_as_an_attach_to_the_main_session() {
    let request = ShellAttachRequest {
        main: true,
        ..Default::default()
    };
    let ClientMessage::Attach { session, user, .. } = open(&terminal(Some("agent")), &request)
    else {
        panic!("main must never open an ephemeral shell");
    };
    assert_eq!((session.as_deref(), user), (Some("main"), None));
    assert!(
        super::relay_io::validate_input(&ClientMessage::Detach, request.target().is_persistent())
            .is_ok()
    );
    // The web UI may attach to `main`: it changes nothing about what runs.
    let browser = super::transport::Transport::Browser;
    assert!(super::transport::ensure_request(browser, &request).is_ok());
}

fn attach_opening(session: Option<&str>) -> ClientMessage {
    ClientMessage::Attach {
        version: 2,
        session: session.map(Into::into),
        command: vec!["/bin/sh".into()],
        user: None,
        cwd: None,
        rows: 24,
        cols: 80,
    }
}

#[test]
fn readiness_must_match_the_opening_and_old_guests_get_a_restart_hint() {
    let attached = |session: Option<&str>| ServerMessage::Attached {
        session: session.map(Into::into),
        created: true,
    };
    let open = ClientMessage::Open {
        version: 1,
        command: vec![],
        rows: 24,
        cols: 80,
    };
    assert!(
        Readiness::new(&attach_opening(None))
            .check(ServerMessage::Ready)
            .is_err()
    );
    assert!(Readiness::new(&open).check(attached(None)).is_err());
    let mut readiness = Readiness::new(&attach_opening(None));
    let output = || ServerMessage::Output {
        data: "aA==".into(),
    };
    assert!(readiness.check(output()).is_err());
    // Browsers that predate sessions accept only `ready`, which an ephemeral attach becomes.
    assert_eq!(
        readiness.check(attached(None)).unwrap(),
        ServerMessage::Ready
    );
    assert!(readiness.check(attached(None)).is_err());
    readiness.check(output()).unwrap();
    let detached = || ServerMessage::Detached {
        reason: DetachReason::TakenOver,
    };
    assert!(
        readiness.check(detached()).is_err(),
        "ephemeral shells never detach"
    );
    // A named attach must name the same session, and may end with `Detached`.
    let mut named = Readiness::new(&attach_opening(Some("work")));
    assert!(
        named.check(detached()).is_err(),
        "detached before readiness"
    );
    assert!(named.check(attached(Some("other"))).is_err());
    let work = attached(Some("work"));
    assert_eq!(named.check(work.clone()).unwrap(), work);
    named.check(detached()).unwrap();
    assert!(named.check(ServerMessage::Killed).is_err());
    for message in [
        "unknown variant `attach`, expected one of `open`",
        "named sessions need a newer guest helper",
    ] {
        let error = ServerMessage::Error {
            message: message.into(),
        };
        let expected = ServerMessage::Error {
            message: OLD_GUEST.into(),
        };
        let mut readiness = Readiness::new(&attach_opening(Some("work")));
        assert_eq!(readiness.check(error.clone()).unwrap(), expected);
        assert_eq!(Readiness::new(&open).check(error.clone()).unwrap(), error);
    }
}

#[tokio::test]
async fn bearer_tickets_skip_origin_and_only_bearer_callers_may_override() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let config = firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        ..Default::default()
    };
    let app = crate::App::new(firemage_runtime::Runtime::new(db.clone(), config)).unwrap();
    let terminal = serde_json::json!({"sessions": {"claude": {}}});
    let spec = serde_json::json!({"name":"test", "web_terminal":terminal}).to_string();
    let vm = firemage_queries::insert_vm(&db, &owner.id, "test", spec, "/tmp/absent.sock".into())
        .await
        .unwrap();
    let vm = firemage_queries::set_vm_state(&db, vm, "running", None, None)
        .await
        .unwrap();
    let mut tokens = Vec::new();
    for kind in ["api", "session"] {
        let token = firemage_auth::new_token(kind);
        firemage_queries::insert_credential(
            &db,
            &owner.id,
            firemage_auth::token_hash(&token),
            kind,
            "test",
            firemage_queries::now() + 3600,
        )
        .await
        .unwrap();
        tokens.push(token);
    }
    let router = crate::router(app.clone());
    let post = |bearer: bool, body: &str| {
        let token = &tokens[usize::from(!bearer)];
        let builder = Request::builder()
            .method("POST")
            .uri(format!("/v1/vms/{}/shell/sessions", vm.id))
            .header("content-type", "application/json");
        let builder = if bearer {
            builder.header("authorization", format!("Bearer {token}"))
        } else {
            builder
                .header("origin", "https://console.example.test")
                .header("cookie", format!("__Host-firemage_session={token}"))
                .header(
                    "x-csrf-token",
                    firemage_auth::token_hash(&format!("firemage-browser-csrf:{token}")),
                )
        };
        builder.body(Body::from(body.to_owned())).unwrap()
    };
    let status = |request: Request<Body>| {
        let router = router.clone();
        async move { router.oneshot(request).await.unwrap().status() }
    };
    let (guard, captured) = firemage_logging::capture(tracing::Level::TRACE);
    let response = router
        .clone()
        .oneshot(post(
            true,
            r#"{"command":["sentinel-argv"],"user":"nobody","rows":40}"#,
        ))
        .await
        .unwrap();
    drop(guard);
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let session: firemage_wire::WebShellSession = serde_json::from_slice(&body).unwrap();
    // The issue is logged with the VM; never the ticket, the caller's token or the argv.
    let log = captured.text();
    assert!(
        log.contains("shell ticket issued") && log.contains(&vm.id),
        "{log}"
    );
    for secret in [session.ticket.as_str(), tokens[0].as_str(), "sentinel-argv"] {
        assert!(!log.contains(secret), "{log}");
    }
    let ticket = app.shell.take(&session.ticket).unwrap();
    assert_eq!(ticket.transport, Transport::Bearer);
    assert_eq!(ticket.request.user.as_deref(), Some("nobody"));
    assert_eq!(status(post(false, "{}")).await, StatusCode::OK);
    // An empty body is the default request whatever its content type; other bodies are JSON.
    let mut form = post(true, "");
    form.headers_mut().insert(
        "content-type",
        "application/x-www-form-urlencoded".parse().unwrap(),
    );
    assert_eq!(status(form).await, StatusCode::OK);
    let mut form = post(true, "user=root");
    form.headers_mut().insert(
        "content-type",
        "application/x-www-form-urlencoded".parse().unwrap(),
    );
    assert_eq!(status(form).await, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(
        status(post(true, "{")).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // The web UI will pick sessions, so a browser ticket may name one; it is not an override.
    assert_eq!(
        status(post(false, r#"{"session":"work"}"#)).await,
        StatusCode::OK
    );
    assert_eq!(
        status(post(false, r#"{"session":"main"}"#)).await,
        StatusCode::BAD_REQUEST
    );
    // The spec alone defines a configured session: any caller may select it, none may override.
    assert_eq!(
        status(post(false, r#"{"session":"claude"}"#)).await,
        StatusCode::OK
    );
    for body in [
        r#"{"session":"claude","user":"root"}"#,
        r#"{"session":"claude","command":["/bin/sh"]}"#,
    ] {
        assert_eq!(status(post(true, body)).await, StatusCode::BAD_REQUEST);
    }
    for body in [r#"{"user":"root"}"#, r#"{"command":["/bin/sh"]}"#] {
        assert_eq!(status(post(false, body)).await, StatusCode::BAD_REQUEST);
    }
    for body in [r#"{"command":[]}"#, r#"{"user":"../x"}"#, r#"{"rows":0}"#] {
        assert_eq!(status(post(true, body)).await, StatusCode::BAD_REQUEST);
    }
    let mut foreign = post(true, "{}");
    foreign
        .headers_mut()
        .insert("origin", "https://evil.example".parse().unwrap());
    assert_eq!(status(foreign).await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn session_list_and_kill_need_admin_csrf_valid_names_and_a_running_vm() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let viewer = firemage_queries::add_user(&db, "viewer".into(), None, false, None)
        .await
        .unwrap();
    let config = firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        ..Default::default()
    };
    let app = crate::App::new(firemage_runtime::Runtime::new(db.clone(), config)).unwrap();
    let spec = serde_json::json!({"name":"test", "web_terminal":{}}).to_string();
    let vm = firemage_queries::insert_vm(&db, &owner.id, "test", spec, "/tmp/absent.sock".into())
        .await
        .unwrap();
    let mut tokens = Vec::new();
    for (user, kind) in [(&owner, "api"), (&owner, "session"), (&viewer, "api")] {
        let token = firemage_auth::new_token(kind);
        let hash = firemage_auth::token_hash(&token);
        let expires = firemage_queries::now() + 3600;
        firemage_queries::insert_credential(&db, &user.id, hash, kind, "test", expires)
            .await
            .unwrap();
        tokens.push(token);
    }
    let router = crate::router(app);
    let call = |method: &str, path: &str, token: usize, csrf: bool| {
        let uri = format!("/v1/vms/{}/shell/sessions{path}", vm.id);
        let builder = Request::builder().method(method).uri(uri);
        let browser = token == 1;
        let token = &tokens[token];
        let builder = if browser {
            let builder = builder
                .header("origin", "https://console.example.test")
                .header("cookie", format!("__Host-firemage_session={token}"));
            if csrf {
                let value = firemage_auth::token_hash(&format!("firemage-browser-csrf:{token}"));
                builder.header("x-csrf-token", value)
            } else {
                builder
            }
        } else {
            builder.header("authorization", format!("Bearer {token}"))
        };
        let router = router.clone();
        let request = builder.body(Body::empty()).unwrap();
        async move { router.oneshot(request).await.unwrap().status() }
    };
    // Not running yet: authorization passes and the running check refuses.
    assert_eq!(call("GET", "", 0, false).await, StatusCode::CONFLICT);
    firemage_queries::set_vm_state(&db, vm.clone(), "running", None, None)
        .await
        .unwrap();
    // No guest answers in this test, so reaching it shows as 502.
    assert_eq!(call("GET", "", 0, false).await, StatusCode::BAD_GATEWAY);
    assert_eq!(
        call("DELETE", "/work", 0, false).await,
        StatusCode::BAD_GATEWAY
    );
    assert_eq!(call("GET", "", 2, false).await, StatusCode::FORBIDDEN);
    assert_eq!(
        call("DELETE", "/work", 2, false).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call("DELETE", "/Work", 0, false).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call("DELETE", "/main", 0, false).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call("DELETE", "/work", 1, false).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call("DELETE", "/work", 1, true).await,
        StatusCode::BAD_GATEWAY
    );
    let other = "/v1/vms/00000000-0000-4000-8000-000000000009/shell/sessions";
    let request = Request::builder()
        .uri(other)
        .header("authorization", format!("Bearer {}", tokens[0]))
        .body(Body::empty())
        .unwrap();
    let status = router.clone().oneshot(request).await.unwrap().status();
    assert_eq!(status, StatusCode::NOT_FOUND);
}
