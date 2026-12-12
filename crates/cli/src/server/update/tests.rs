use crate::args::{Cli, Command, HostUpdate};
use clap::Parser;
use firemage_client::Client;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Step {
    method: &'static str,
    path: &'static str,
    body: Value,
    response: Option<Value>,
    status: u16,
}
fn status(version: &str) -> Value {
    json!({"available":false,"current_version":version})
}
fn selected(version: &str) -> Value {
    json!({"available":true,"current_version":"0.36.0","version":version,"release_id":"a".repeat(64),"blocked":[]})
}
fn step(method: &'static str, path: &'static str, body: Value, response: Value) -> Step {
    Step {
        method,
        path,
        body,
        response: Some(response),
        status: 200,
    }
}
async fn fixture(steps: Vec<Step>) -> (Client, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        for expected in steps {
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut bytes = Vec::new();
            while !bytes.ends_with(b"\r\n\r\n") {
                bytes.push(stream.read_u8().await.unwrap());
                assert!(bytes.len() < 16384);
            }
            let header = String::from_utf8(bytes).unwrap();
            assert!(header.starts_with(&format!(
                "{} {} HTTP/1.1\r\n",
                expected.method, expected.path
            )));
            assert!(
                header
                    .to_ascii_lowercase()
                    .contains("authorization: bearer fixture-key\r\n")
            );
            let size = header
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .map_or(0, |(_, size)| size.trim().parse::<usize>().unwrap());
            assert!(size < 1024);
            let mut body = vec![0; size];
            stream.read_exact(&mut body).await.unwrap();
            if expected.method == "POST" {
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap(),
                    expected.body
                );
            }
            if let Some(body) = expected.response {
                let body = body.to_string();
                stream.write_all(format!("HTTP/1.1 {} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", expected.status, body.len(), body).as_bytes()).await.unwrap();
            }
        }
    });
    (
        Client::new(
            &format!("http://{address}"),
            None,
            Some("fixture-key".into()),
        )
        .unwrap(),
        task,
    )
}

#[test]
fn named_profile_and_explicit_version_are_remote_commands() {
    let cli = Cli::try_parse_from([
        "firemage",
        "--server",
        "staging",
        "update",
        "install",
        "--version",
        "0.37.0",
    ])
    .unwrap();
    assert_eq!(cli.server_profile.as_deref(), Some("staging"));
    assert!(!cli.command.is_local());
    assert!(
        matches!(cli.command, Command::Update(HostUpdate::Install { version }) if version == "0.37.0")
    );
    assert!(Cli::try_parse_from(["firemage", "update", "install"]).is_err());
}

#[tokio::test]
async fn older_latest_only_server_cannot_install_a_different_target() {
    let (client, task) = fixture(vec![
        step(
            "GET",
            "/v1/host/updates/status",
            Value::Null,
            status("0.36.0"),
        ),
        step(
            "POST",
            "/v1/host/updates/check",
            json!({"version":"0.37.0"}),
            selected("0.38.0"),
        ),
    ])
    .await;
    let error = super::run(
        HostUpdate::Install {
            version: "0.37.0".into(),
        },
        &client,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("no install was sent"));
    task.await.unwrap();
}

#[tokio::test]
async fn same_version_is_healthy_without_check_or_install() {
    let (client, task) = fixture(vec![
        step(
            "GET",
            "/v1/host/updates/status",
            Value::Null,
            status("0.36.0"),
        ),
        step("GET", "/health", Value::Null, json!({"status":"ok"})),
    ])
    .await;
    let result = super::run(
        HostUpdate::Install {
            version: "0.36.0".into(),
        },
        &client,
    )
    .await
    .unwrap();
    assert_eq!(result["changed"], false);
    task.await.unwrap();
}

#[tokio::test]
async fn install_is_bound_once_and_reconnects_after_ack_or_lost_response() {
    for uncertain in [false, true] {
        let (client, task) = fixture(vec![
            step(
                "GET",
                "/v1/host/updates/status",
                Value::Null,
                status("0.36.0"),
            ),
            step(
                "POST",
                "/v1/host/updates/check",
                json!({"version":"0.37.0"}),
                selected("0.37.0"),
            ),
            Step {
                method: "POST",
                path: "/v1/host/updates/install",
                body: json!({"release_id":"a".repeat(64)}),
                response: if uncertain {
                    None
                } else {
                    Some(json!({"status":"restarting","version":"0.37.0"}))
                },
                status: 200,
            },
            step(
                "GET",
                "/v1/host/updates/status",
                Value::Null,
                status("0.37.0"),
            ),
            step("GET", "/health", Value::Null, json!({"status":"ok"})),
        ])
        .await;
        let result = super::run(
            HostUpdate::Install {
                version: "0.37.0".into(),
            },
            &client,
        )
        .await
        .unwrap();
        assert_eq!(result["recovered_unknown_outcome"], uncertain);
        assert_eq!(result["version"], "0.37.0");
        task.await.unwrap();
    }
}

#[tokio::test]
async fn selection_race_refuses_once_and_requires_status_inspection() {
    let (client, task) = fixture(vec![
        step(
            "GET",
            "/v1/host/updates/status",
            Value::Null,
            status("0.36.0"),
        ),
        step(
            "POST",
            "/v1/host/updates/check",
            json!({"version":"0.37.0"}),
            selected("0.37.0"),
        ),
        Step {
            method: "POST",
            path: "/v1/host/updates/install",
            body: json!({"release_id":"a".repeat(64)}),
            response: Some(json!({"error":"selection changed"})),
            status: 400,
        },
    ])
    .await;
    let error = super::run(
        HostUpdate::Install {
            version: "0.37.0".into(),
        },
        &client,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("HTTP 400"));
    assert!(error.to_string().contains("status before retrying"));
    task.await.unwrap();
}

#[tokio::test]
async fn unconfirmed_version_has_a_bounded_failure_without_install_retry() {
    let (client, task) = fixture(vec![step(
        "GET",
        "/v1/host/updates/status",
        Value::Null,
        status("0.36.0"),
    )])
    .await;
    let error = super::run::wait_for_version(
        &client,
        "0.37.0",
        Duration::from_secs(1),
        Duration::from_millis(20),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("not confirmed"));
    task.await.unwrap();
}

#[tokio::test]
async fn healthy_target_is_a_noop_despite_historical_failure() {
    let mut failed = status("0.37.0");
    failed["last_update"] =
        json!({"version":"0.37.0","phase":"failed","message":"historical failure"});
    let (client, task) = fixture(vec![
        step("GET", "/v1/host/updates/status", Value::Null, failed),
        step("GET", "/health", Value::Null, json!({"status":"ok"})),
    ])
    .await;
    let result = super::run(
        HostUpdate::Install {
            version: "0.37.0".into(),
        },
        &client,
    )
    .await
    .unwrap();
    assert_eq!(result["changed"], false);
    assert_eq!(result["status"], "current");
    task.await.unwrap();
}

#[tokio::test]
async fn explicit_attempt_can_retry_a_historical_failed_target() {
    let mut failed = status("0.36.0");
    failed["last_update"] =
        json!({"version":"0.37.0","phase":"failed","message":"historical failure"});
    let mut completed = status("0.37.0");
    completed["last_update"] = json!({"version":"0.37.0","phase":"complete","message":"verified"});
    let (client, task) = fixture(vec![
        step("GET", "/v1/host/updates/status", Value::Null, failed),
        step(
            "POST",
            "/v1/host/updates/check",
            json!({"version":"0.37.0"}),
            selected("0.37.0"),
        ),
        step(
            "POST",
            "/v1/host/updates/install",
            json!({"release_id":"a".repeat(64)}),
            json!({"status":"restarting","version":"0.37.0"}),
        ),
        step("GET", "/v1/host/updates/status", Value::Null, completed),
        step("GET", "/health", Value::Null, json!({"status":"ok"})),
    ])
    .await;
    let result = super::run(
        HostUpdate::Install {
            version: "0.37.0".into(),
        },
        &client,
    )
    .await
    .unwrap();
    assert_eq!(result["changed"], true);
    assert_eq!(result["version"], "0.37.0");
    task.await.unwrap();
}

#[tokio::test]
async fn new_failed_journal_after_one_install_remains_a_failure() {
    let mut failed = status("0.36.0");
    failed["last_update"] =
        json!({"version":"0.37.0","phase":"failed","message":"new failed outcome"});
    let (client, task) = fixture(vec![
        step(
            "GET",
            "/v1/host/updates/status",
            Value::Null,
            status("0.36.0"),
        ),
        step(
            "POST",
            "/v1/host/updates/check",
            json!({"version":"0.37.0"}),
            selected("0.37.0"),
        ),
        step(
            "POST",
            "/v1/host/updates/install",
            json!({"release_id":"a".repeat(64)}),
            json!({"status":"restarting","version":"0.37.0"}),
        ),
        step("GET", "/v1/host/updates/status", Value::Null, failed),
    ])
    .await;
    let error = super::run(
        HostUpdate::Install {
            version: "0.37.0".into(),
        },
        &client,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("journal reports failure"));
    task.await.unwrap();
}
