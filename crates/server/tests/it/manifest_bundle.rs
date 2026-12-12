use super::manifest_apply::{fixture, post};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

const MANIFEST: &str = r#"version = 1
secrets = [{ name = "token", env = "SERVER_ONLY_VARIABLE" }]
networks = [{ file = "common/network.toml" }]

[[assets]]
alias = "source"
filename = "source.tar.gz"
file = "inputs/source.tar.gz"

[[assets]]
alias = "boot"
filename = "boot.sh"
file = "inputs/boot.sh"
"#;

fn bundle(source: &str, variables: Value) -> Value {
    let network = "name = \"${NET}\"\nsubnet = \"10.77.2.0/29\"\ngateway = \"10.77.2.1\"\npolicy = { mode = \"firemage-only\" }\n";
    json!({
        "manifest": "main.toml",
        "files": {
            "main.toml": STANDARD.encode(MANIFEST),
            "common/network.toml": STANDARD.encode(network),
            "inputs/source.tar.gz": STANDARD.encode(source),
            "inputs/boot.sh": STANDARD.encode("#!/bin/sh\n"),
        },
        "variables": variables,
    })
}

fn keys(plan: &Value) -> Vec<(String, String, String)> {
    plan["differences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            let text = |key: &str| change[key].as_str().unwrap().to_owned();
            (text("section"), text("key"), text("action"))
        })
        .collect()
}

// Plan reports what apply then does, writes nothing, and a converged bundle plans empty.
#[tokio::test]
async fn bundle_plan_matches_apply_and_converges() {
    let (_dir, router, tokens) = fixture().await;
    let admin = Some(tokens[0].as_str());
    let input = bundle("archive", json!({"NET": "bundle"}));
    let (status, plan) = post(&router, "/v1/manifests/bundle/plan", admin, input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let expected = vec![
        ("assets".into(), "boot".into(), "created".into()),
        ("networks".into(), "bundle".into(), "created".into()),
    ];
    assert_eq!(keys(&plan), expected);
    assert_eq!(plan["secrets"], json!(["token"]));
    assert_eq!(plan["truncated"], json!(false));
    let (status, again) = post(&router, "/v1/manifests/bundle/plan", admin, input.clone()).await;
    assert_eq!((status, keys(&again)), (StatusCode::OK, expected));

    let (status, applied) = post(&router, "/v1/manifests/bundle/apply", admin, input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let boot = applied["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "boot");
    assert_eq!(boot.unwrap()["action"], "created");
    let (_, converged) = post(&router, "/v1/manifests/bundle/plan", admin, input).await;
    assert_eq!(converged["differences"], json!([]), "{converged}");

    let changed = bundle("new archive", json!({"NET": "bundle"}));
    let (_, plan) = post(&router, "/v1/manifests/bundle/plan", admin, changed).await;
    let update = ("assets".into(), "source".into(), "updated".into());
    assert_eq!(keys(&plan), vec![update]);
}

// Variables come only from the bundle, readers are refused, and secrets must already exist.
#[tokio::test]
async fn bundle_refuses_unset_variables_readers_and_missing_secrets() {
    let (_dir, router, tokens) = fixture().await;
    let uri = "/v1/manifests/bundle/plan";
    let (status, body) = post(&router, uri, Some(&tokens[0]), bundle("archive", json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let input = bundle("archive", json!({"NET": "bundle"}));
    let (status, _) = post(&router, uri, Some(&tokens[1]), input.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // The second administrator's library has no `token` secret.
    let (status, body) = post(&router, uri, Some(&tokens[2]), input).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

// A bundle near the 8 MiB file limit fits the route's body limit despite base64.
#[tokio::test]
async fn bundle_of_seven_mebibytes_is_accepted() {
    let (_dir, router, tokens) = fixture().await;
    let source = "x".repeat(7 * 1024 * 1024);
    let input = bundle(&source, json!({"NET": "bundle"}));
    let (status, plan) = post(
        &router,
        "/v1/manifests/bundle/plan",
        Some(&tokens[0]),
        input,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
}
